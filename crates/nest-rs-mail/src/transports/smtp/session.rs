use std::fmt::Display;
use std::time::Duration;

use lettre::Message;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::commands::{Auth, Data, Ehlo, Mail, Quit, Rcpt, Rset, Starttls};
use lettre::transport::smtp::extension::{Extension, MailBodyParameter, MailParameter, ServerInfo};
use tokio::io::{AsyncBufRead, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_util::either::Either;

use super::dialer::{SmtpDialer, within};
use super::error::{Refusal, SmtpError, Step};
use super::reply::Reply;
use crate::backend::Security;

/// A connection the server answers mail commands on: opened, encrypted as its
/// URL says, and signed in to where the config holds a credential.
pub(super) struct SmtpSession {
    stream: BufReader<Either<TcpStream, TlsStream<TcpStream>>>,
    /// What the server offers, as it said it on the connection a mail takes.
    offered: ServerInfo,
    command_timeout: Duration,
    /// Whether the last transaction ended with the server awaiting another.
    usable: bool,
}

impl SmtpSession {
    pub(super) async fn open(dialer: &SmtpDialer) -> Result<Self, SmtpError> {
        let connected = dialer.connect().await?;
        // A server greets once: in clear, where STARTTLS encrypts.
        let (stream, greets) = match dialer.server.security {
            Security::Plaintext => (Either::Left(connected), true),
            Security::Tls => (Either::Right(dialer.encrypt(connected).await?), true),
            Security::StartTls => {
                let agreed = start_tls(dialer, connected).await?;
                (Either::Right(dialer.encrypt(agreed).await?), false)
            }
        };
        let mut stream = BufReader::new(stream);
        let offered = introduced(dialer, &mut stream, greets).await?;
        if let Some(credentials) = dialer.credentials() {
            let mechanism = offered
                .get_auth_mechanism(&[Mechanism::Plain, Mechanism::Login])
                .ok_or(SmtpError::NoAuth)?;
            let signing_in = sign_in(&mut stream, mechanism, &credentials);
            within(Step::Auth, dialer.command_timeout, signing_in).await?;
        }
        Ok(Self {
            stream,
            offered,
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
        say(&mut self.stream, Step::Message, &stuffed(&written)).await?;
        hear(&mut self.stream, Step::Message).await?;
        Ok(())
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
        let offered = &self.offered;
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
        self.ask(Step::Quit, Quit).await
    }

    async fn ask(&mut self, step: Step, command: impl Display) -> Result<(), SmtpError> {
        let asked = ask(&mut self.stream, step, command);
        within(step, self.command_timeout, asked).await?;
        Ok(())
    }
}

/// What the server offers once told who the client is, its greeting heard first
/// where it `greets`.
async fn introduced<S: AsyncRead + AsyncWrite + Unpin>(
    dialer: &SmtpDialer,
    stream: &mut BufReader<S>,
    greets: bool,
) -> Result<ServerInfo, SmtpError> {
    within(Step::Ehlo, dialer.command_timeout, async {
        if greets {
            hear(stream, Step::Ehlo).await?;
        }
        ask(stream, Step::Ehlo, Ehlo::new(dialer.hello.clone()))
            .await?
            .offered()
            .ok_or(SmtpError::Unreadable { step: Step::Ehlo })
    })
    .await
}

/// Agree on STARTTLS in clear. What the server says here is believed for nothing
/// but the upgrade: it is asked EHLO again once encrypted.
async fn start_tls(dialer: &SmtpDialer, stream: TcpStream) -> Result<TcpStream, SmtpError> {
    let mut stream = BufReader::new(stream);
    let offered = introduced(dialer, &mut stream, true).await?;
    if !offered.supports_feature(Extension::StartTls) {
        return Err(SmtpError::NoStartTls);
    }
    let asked = ask(&mut stream, Step::StartTls, Starttls);
    within(Step::StartTls, dialer.command_timeout, asked).await?;
    if !stream.buffer().is_empty() {
        return Err(SmtpError::Injected);
    }
    Ok(stream.into_inner())
}

/// Sign in by `mechanism`, answering each challenge until the server is done.
async fn sign_in<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufReader<S>,
    mechanism: Mechanism,
    credentials: &Credentials,
) -> Result<(), SmtpError> {
    let mut next = Auth::new(mechanism, credentials.clone(), None);
    loop {
        // lettre's error may quote the challenge.
        let Ok(command) = next else {
            return Err(SmtpError::Unreadable { step: Step::Auth });
        };
        let Some(challenge) = ask(stream, Step::Auth, command).await?.challenge() else {
            return Ok(());
        };
        next = Auth::new_from_response(mechanism, credentials.clone(), &challenge);
    }
}

async fn ask<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufReader<S>,
    step: Step,
    command: impl Display,
) -> Result<Reply, SmtpError> {
    say(stream, step, command.to_string().as_bytes()).await?;
    hear(stream, step).await
}

async fn say(
    stream: &mut (impl AsyncWrite + Unpin),
    step: Step,
    written: &[u8],
) -> Result<(), SmtpError> {
    let lost = |error| SmtpError::lost(step, &error);
    stream.write_all(written).await.map_err(lost)?;
    stream.flush().await.map_err(lost)
}

/// The server's next reply, where `step` takes it.
async fn hear(stream: &mut (impl AsyncBufRead + Unpin), step: Step) -> Result<Reply, SmtpError> {
    let reply = Reply::read(stream, step).await?;
    match reply.code() {
        400.. => Err(SmtpError::Refused {
            step,
            refusal: reply.refusal(),
        }),
        code if !step.takes(code) => Err(SmtpError::OutOfStep { step, code }),
        _ => Ok(reply),
    }
}

/// `mail` as DATA hands it over, ended by the line holding a dot alone: a line
/// opening with a dot takes a second (RFC 5321 §4.5.2). A bare CR or LF opens one
/// too, since some servers read it as a line's end.
fn stuffed(mail: &[u8]) -> Vec<u8> {
    let mut written = Vec::with_capacity(mail.len() + b"\r\n.\r\n".len());
    let mut opens = true;
    for &byte in mail {
        if opens && byte == b'.' {
            written.push(b'.');
        }
        written.push(byte);
        opens = matches!(byte, b'\r' | b'\n');
    }
    if !mail.ends_with(b"\r\n") {
        written.extend_from_slice(b"\r\n");
    }
    written.extend_from_slice(b".\r\n");
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_opening_with_a_dot_takes_a_second_and_the_mail_ends_on_a_line_of_its_own() {
        for (mail, written) in [
            (".\r\n", "..\r\n.\r\n"),
            ("a\r\n.b\r\n", "a\r\n..b\r\n.\r\n"),
            ("a\n.\nb", "a\n..\nb\r\n.\r\n"),
            ("a\r.", "a\r..\r\n.\r\n"),
            ("a.b", "a.b\r\n.\r\n"),
        ] {
            assert_eq!(stuffed(mail.as_bytes()), written.as_bytes(), "{mail:?}");
        }
    }
}
