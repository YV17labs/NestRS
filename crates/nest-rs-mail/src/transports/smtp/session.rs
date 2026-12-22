use std::time::Duration;

use lettre::transport::smtp::authentication::Mechanism;
use lettre::transport::smtp::client::AsyncSmtpConnection;
use lettre::transport::smtp::commands::{Data, Ehlo, Mail, Rcpt, Starttls};
use lettre::transport::smtp::extension::{Extension, ServerInfo};
use lettre::transport::smtp::response::Response;
use lettre::{Message, address::Envelope};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

use super::dialer::{SmtpDialer, within};
use super::error::{SmtpError, Step};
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
        })
    }

    /// Hand `mail` over to every recipient its envelope names.
    pub(super) async fn send(&mut self, mail: &Message) -> Result<(), SmtpError> {
        let envelope: &Envelope = mail.envelope();
        self.ask(Step::Mail, Mail::new(envelope.from().cloned(), vec![]))
            .await?;
        for recipient in envelope.to() {
            self.ask(Step::Rcpt, Rcpt::new(recipient.clone(), vec![]))
                .await?;
        }
        self.ask(Step::Data, Data).await?;
        self.connection
            .message(&mail.formatted())
            .await
            .map_err(|error| SmtpError::at(Step::Message, &error))?;
        Ok(())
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

    async fn ask(
        &mut self,
        step: Step,
        command: impl std::fmt::Display,
    ) -> Result<Response, SmtpError> {
        within(step, self.command_timeout, async {
            self.connection
                .command(command)
                .await
                .map_err(|error| SmtpError::at(step, &error))
        })
        .await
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
            code: answer.code().into(),
        })
    }
}

fn lost(step: Step, error: &std::io::Error) -> SmtpError {
    SmtpError::Lost {
        step,
        kind: error.kind(),
    }
}
