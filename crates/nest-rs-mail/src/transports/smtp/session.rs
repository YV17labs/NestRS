use std::time::Duration;

use lettre::Message;
use lettre::transport::smtp::authentication::Mechanism;
use lettre::transport::smtp::client::AsyncSmtpConnection;
use lettre::transport::smtp::commands::{Data, Ehlo, Mail, Rcpt, Rset, Starttls};
use lettre::transport::smtp::extension::{Extension, MailBodyParameter, MailParameter, ServerInfo};
use lettre::transport::smtp::response::{Response, Severity};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

use super::dialer::{SmtpDialer, within};
use super::error::{Refusal, SmtpError, Step};
use super::stream::SmtpStream;
use crate::backend::Security;

/// The most a reply read by hand may hold.
const LONGEST_REPLY: u64 = 100_000;

/// What lettre reads as the greeting of a connection whose own went by in clear.
const GREETING: &[u8] = b"220 ready\r\n";

/// A connection the server answers mail commands on: opened, encrypted as its
/// URL says, and signed in to where the config holds a credential.
pub(super) struct SmtpSession {
    connection: AsyncSmtpConnection,
    command_timeout: Duration,
    /// Whether the last transaction ended with the server awaiting another.
    usable: bool,
}

impl SmtpSession {
    pub(super) async fn open(dialer: &SmtpDialer) -> Result<Self, SmtpError> {
        let connected = dialer.connect().await?;
        let stream = match dialer.server.security {
            Security::Plaintext => SmtpStream::plain(connected),
            Security::Tls => SmtpStream::tls(dialer.encrypt(connected).await?),
            Security::StartTls => {
                let agreed = start_tls(dialer, connected).await?;
                SmtpStream::tls(dialer.encrypt(agreed).await?).replaying(GREETING)
            }
        };
        let mut connection = within(Step::Ehlo, dialer.command_timeout, async {
            AsyncSmtpConnection::connect_with_transport(Box::new(stream), &dialer.hello)
                .await
                .map_err(|error| SmtpError::at(Step::Ehlo, &error))
        })
        .await?;
        if let Some(credentials) = dialer.credentials() {
            const MECHANISMS: [Mechanism; 2] = [Mechanism::Plain, Mechanism::Login];
            if connection
                .server_info()
                .get_auth_mechanism(&MECHANISMS)
                .is_none()
            {
                return Err(SmtpError::NoAuth);
            }
            within(Step::Auth, dialer.command_timeout, async {
                connection
                    .auth(&MECHANISMS, &credentials)
                    .await
                    .map_err(|error| SmtpError::at(Step::Auth, &error))
            })
            .await?;
        }
        Ok(Self {
            connection,
            command_timeout: dialer.command_timeout,
            usable: true,
        })
    }

    /// Hand `mail` over to every recipient its envelope names, or to none: one
    /// refused resets the transaction before any is mailed, so the mail sent
    /// again reaches no one twice.
    pub(super) async fn send(&mut self, mail: &Message) -> Result<(), SmtpError> {
        let sent = self.transact(mail).await;
        if let Err(refused) = &sent {
            self.usable = match refused {
                SmtpError::NonAscii => true,
                SmtpError::Refused { refusal, .. } | SmtpError::Recipients { refusal, .. } => {
                    !refusal.closes() && self.ask(Step::Reset, Rset).await.is_ok()
                }
                _ => false,
            };
        }
        sent
    }

    /// Whether another mail may be handed over on this connection.
    pub(super) const fn is_usable(&self) -> bool {
        self.usable
    }

    async fn transact(&mut self, mail: &Message) -> Result<(), SmtpError> {
        let (envelope, written) = (mail.envelope(), mail.formatted());
        let parameters = self.parameters(mail, &written)?;
        self.ask(Step::Mail, Mail::new(envelope.from().cloned(), parameters))
            .await?;
        self.name_recipients(mail).await?;
        self.ask(Step::Data, Data).await?;
        // Under the whole send's bound alone: a server scans a mail before it
        // answers, and one cut here may have been accepted.
        let answered = self.connection.message(&written).await;
        in_step(Step::Message, answered)
    }

    /// What `MAIL` asks of the server for an address outside ASCII, wherever the
    /// mail holds it: in its envelope or, whole, in a header.
    fn parameters(&self, mail: &Message, written: &[u8]) -> Result<Vec<MailParameter>, SmtpError> {
        let envelope = mail.envelope();
        let ascii = |address: &lettre::Address| AsRef::<str>::as_ref(address).is_ascii();
        if written.is_ascii()
            && envelope.from().is_none_or(ascii)
            && envelope.to().iter().all(ascii)
        {
            return Ok(vec![]);
        }
        let offered = self.connection.server_info();
        if offered.supports_feature(Extension::SmtpUtfEight)
            && offered.supports_feature(Extension::EightBitMime)
        {
            Ok(vec![
                MailParameter::SmtpUtfEight,
                MailParameter::Body(MailBodyParameter::EightBitMime),
            ])
        } else {
            Err(SmtpError::NonAscii)
        }
    }

    /// Name every recipient, whichever is refused, so the failure says how many
    /// were.
    async fn name_recipients(&mut self, mail: &Message) -> Result<(), SmtpError> {
        let recipients = mail.envelope().to();
        let mut refused = 0;
        let mut kept: Option<Refusal> = None;
        for recipient in recipients {
            match self
                .ask(Step::Rcpt, Rcpt::new(recipient.clone(), vec![]))
                .await
            {
                Ok(()) => {}
                Err(SmtpError::Refused { refusal, .. }) if !refusal.closes() => {
                    refused += 1;
                    if kept
                        .as_ref()
                        .is_none_or(|kept| refusal.is_permanent() && !kept.is_permanent())
                    {
                        kept = Some(refusal);
                    }
                }
                Err(failed) => return Err(failed),
            }
        }
        match kept {
            None => Ok(()),
            Some(refusal) => Err(SmtpError::Recipients {
                refused,
                of: recipients.len(),
                refusal,
            }),
        }
    }

    /// Say goodbye, and wait no longer than one command for the answer.
    pub(super) async fn quit(mut self) -> Result<(), SmtpError> {
        within(Step::Quit, self.command_timeout, async {
            self.connection
                .quit()
                .await
                .map_err(|error| SmtpError::at(Step::Quit, &error))
        })
        .await?;
        Ok(())
    }

    async fn ask(&mut self, step: Step, command: impl std::fmt::Display) -> Result<(), SmtpError> {
        within(step, self.command_timeout, async {
            in_step(step, self.connection.command(command).await)
        })
        .await
    }
}

/// The answer to `step`, of the one class it takes: another positive one answers
/// some other command, and going on would hand the mail to whatever reads next.
fn in_step(
    step: Step,
    answered: Result<Response, lettre::transport::smtp::Error>,
) -> Result<(), SmtpError> {
    let code = answered
        .map_err(|error| SmtpError::at(step, &error))?
        .code();
    let taken = match step {
        Step::Data => Severity::PositiveIntermediate,
        _ => Severity::PositiveCompletion,
    };
    if code.severity == taken {
        Ok(())
    } else {
        Err(SmtpError::OutOfStep {
            step,
            code: code.into(),
        })
    }
}

/// Agree on STARTTLS in clear, by hand: lettre dials its own handshake, whose
/// trust is not `ClientTls`'s. What the server says here is believed for nothing
/// but the upgrade: it says EHLO again once encrypted.
async fn start_tls(dialer: &SmtpDialer, stream: TcpStream) -> Result<TcpStream, SmtpError> {
    let mut stream = BufReader::new(stream);
    let offered = within(Step::Ehlo, dialer.command_timeout, async {
        reply(&mut stream, Step::Ehlo).await?;
        say(&mut stream, Step::Ehlo, Ehlo::new(dialer.hello.clone())).await?;
        reply(&mut stream, Step::Ehlo).await
    })
    .await?;
    let offered =
        ServerInfo::from_response(&offered).map_err(|error| SmtpError::at(Step::Ehlo, &error))?;
    if !offered.supports_feature(Extension::StartTls) {
        return Err(SmtpError::NoStartTls);
    }
    within(Step::StartTls, dialer.command_timeout, async {
        say(&mut stream, Step::StartTls, Starttls).await?;
        reply(&mut stream, Step::StartTls).await
    })
    .await?;
    if !stream.buffer().is_empty() {
        return Err(SmtpError::Injected);
    }
    Ok(stream.into_inner())
}

async fn say(
    stream: &mut BufReader<TcpStream>,
    step: Step,
    command: impl std::fmt::Display,
) -> Result<(), SmtpError> {
    stream
        .write_all(command.to_string().as_bytes())
        .await
        .map_err(|error| lost(step, &error))
}

/// The server's next reply, whole and positive: its last line is the one whose
/// code no `-` follows.
async fn reply(stream: &mut BufReader<TcpStream>, step: Step) -> Result<Response, SmtpError> {
    let mut read = Vec::new();
    let mut capped = stream.take(LONGEST_REPLY);
    loop {
        let start = read.len();
        let more = capped
            .read_until(b'\n', &mut read)
            .await
            .map_err(|error| lost(step, &error))?;
        let line = &read[start..];
        if !line.ends_with(b"\n") {
            return Err(if more == 0 && capped.limit() > 0 {
                lost(step, &std::io::ErrorKind::UnexpectedEof.into())
            } else {
                SmtpError::Unreadable { step }
            });
        }
        if line.get(3) != Some(&b'-') {
            break;
        }
    }
    let answer = std::str::from_utf8(&read)
        .ok()
        .and_then(|read| read.parse::<Response>().ok())
        .ok_or(SmtpError::Unreadable { step })?;
    if answer.is_positive() {
        Ok(answer)
    } else {
        Err(SmtpError::Refused {
            step,
            refusal: Refusal::of(&answer),
        })
    }
}

fn lost(step: Step, error: &std::io::Error) -> SmtpError {
    SmtpError::Lost {
        step,
        kind: error.kind(),
    }
}
