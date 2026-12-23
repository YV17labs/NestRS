use std::fmt::Display;
use std::pin::pin;
use std::time::Duration;

use lettre::Message;
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::commands::{Auth, Data, Ehlo, Mail, Quit, Rcpt, Starttls};
use lettre::transport::smtp::extension::{Extension, MailBodyParameter, MailParameter, ServerInfo};
use tokio::io::{AsyncBufRead, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_util::either::Either;

use super::dialer::{SmtpDialer, within};
use super::error::{SmtpError, Step};
use super::reply::Reply;
use crate::backend::Security;

/// A connection the server answers mail commands on: opened, encrypted as its
/// URL says, and signed in to where the config holds a credential.
pub(super) struct SmtpSession<S = TcpStream> {
    stream: BufReader<Either<S, TlsStream<S>>>,
    /// What the server offers, as it said it on the connection a mail takes.
    offered: ServerInfo,
    command_timeout: Duration,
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
        })
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> SmtpSession<S> {
    /// Hand `mail` over to every recipient its envelope names, or to none, and
    /// answer the session the next mail may take. The first failure is the answer,
    /// at once, and its connection closes with it: the transaction may still be
    /// open on the server, its recipients named.
    pub(super) async fn send(mut self, mail: &Message) -> Result<Self, SmtpError> {
        match self.transact(mail).await {
            Ok(()) => Ok(self),
            Err(failed) => {
                // A zero wait still says it: `timeout` polls the exchange before
                // its clock.
                self.quit(Duration::ZERO).await;
                Err(failed)
            }
        }
    }

    async fn transact(&mut self, mail: &Message) -> Result<(), SmtpError> {
        let (envelope, written) = (mail.envelope(), mail.formatted());
        let parameters = self.parameters(mail, &written)?;
        self.ask(Step::Mail, Mail::new(envelope.from().cloned(), parameters))
            .await?;
        for recipient in envelope.to() {
            self.ask(Step::Rcpt, Rcpt::new(recipient.clone(), vec![]))
                .await?;
        }
        self.ask(Step::Data, Data).await?;
        // Under the whole send's bound alone: a server scans a mail before it
        // answers, and one cut here may have been accepted.
        hand_over(&mut self.stream, &stuffed(&written)).await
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

    /// Say goodbye, as a client does before it closes (RFC 5321 §4.1.1.10), and
    /// wait `wait` at most for the answer, which changes nothing. Nothing is said on
    /// a connection still holding a record of what was cut short: the goodbye would
    /// write it first, a message's ending dot included.
    pub(super) async fn quit(mut self, wait: Duration) {
        if matches!(self.stream.get_ref(), Either::Right(tls) if tls.get_ref().1.wants_write()) {
            return;
        }
        let goodbye = ask(&mut self.stream, Step::Quit, Quit);
        within(Step::Quit, wait, goodbye).await.ok();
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

/// What is written of a message between two hearings of the server: a TLS record.
const PIECE: usize = 16 * 1024;

/// Hand `message` over whole and hear the server accept it. The server is heard
/// all along: one refusing a message before its end may then close, read no
/// further, or read on.
async fn hand_over<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufReader<S>,
    message: &[u8],
) -> Result<(), SmtpError> {
    let (from_server, mut to_server) = tokio::io::split(stream);
    // A byte at a time, so nothing behind the answer is taken from the next mail.
    let mut from_server = BufReader::with_capacity(1, from_server);
    let mut answer = pin!(hear(&mut from_server, Step::Message));
    let saying = async {
        for piece in message.chunks(PIECE) {
            // A socket taking every piece never waits, and the answer is polled
            // only where this does.
            tokio::task::yield_now().await;
            say(&mut to_server, Step::Message, piece).await?;
        }
        Ok::<_, SmtpError>(())
    };
    let (whole, answered) = tokio::select! {
        // The answer first: one already here accepts nothing of this message.
        biased;
        early = &mut answer => (false, early),
        // Where the writing fails, the server may have said why before it closed.
        said = saying => (said.is_ok(), answer.await),
    };
    let code = answered?.code();
    if whole {
        Ok(())
    } else {
        Err(SmtpError::Early { code })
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
    use nest_rs_core::operation_log::OTHER;
    use nest_rs_testing::TestAuthority;
    use tokio::io::{AsyncReadExt as _, DuplexStream, duplex};

    use super::*;
    use crate::MailError;
    use crate::transports::smtp::dialer::connector;

    /// What the pipe to a server holds: less than a cut mail, and more than what is
    /// left of one once it was emptied.
    const PIPE: usize = 1024;

    /// What handing `message` over on `stream` ends in, a hang said unanswered.
    async fn handed_over<S: AsyncRead + AsyncWrite + Unpin>(
        stream: &mut BufReader<S>,
        message: &[u8],
    ) -> Result<(), SmtpError> {
        let handing_over = hand_over(stream, message);
        within(Step::Message, Duration::from_secs(1), handing_over).await
    }

    /// Hold `failed` to its sentence, the class it is recorded under and whether
    /// the same mail would be refused again.
    #[track_caller]
    fn assert_said(failed: SmtpError, sentence: &str, class: &str, permanent: bool) {
        let said = failed.to_string();
        assert!(said.contains(sentence), "{said}");
        assert_eq!(failed.class(), class, "{said}");
        assert_eq!(MailError::from(failed).is_permanent(), permanent, "{said}");
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_given_before_the_message_s_end_is_heard_at_once_and_accepts_nothing() {
        for (answer, sentence, class, permanent) in [
            (
                "552 5.3.4 too big",
                "refused the message with 552 5.3.4",
                "552",
                true,
            ),
            ("452 later", "refused the message with 452", "452", false),
            (
                "250 ok",
                "answered the message with 250 before its end",
                OTHER,
                false,
            ),
            (
                "354 go ahead",
                "answered the message with 354, an answer",
                OTHER,
                false,
            ),
            (
                "words",
                "answer to the message could not be read",
                OTHER,
                false,
            ),
        ] {
            let (client, mut server) = duplex(64);
            let mut stream = BufReader::new(client);
            // The server reads one byte and no more, its connection open.
            let (handed, ()) = tokio::join!(handed_over(&mut stream, &[b'a'; 1024]), async {
                server.read_u8().await.expect("the message begins");
                let answer = format!("{answer}\r\n");
                server.write_all(answer.as_bytes()).await.expect("answered");
            });
            assert_said(handed.expect_err(answer), sentence, class, permanent);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_that_cannot_be_written_ends_in_what_the_server_said() {
        for (words, sentence, class, permanent) in [
            (
                "552 5.3.4 too big\r\n",
                "refused the message with 552 5.3.4",
                "552",
                true,
            ),
            ("552 5.3.4 too", "was lost at the message", OTHER, false),
            ("", "was lost at the message", OTHER, false),
        ] {
            let (client, mut server) = duplex(64);
            // Every write fails, its reader gone, before the server's words come.
            let mut stream = BufReader::new(tokio::io::join(client, duplex(1).0));
            let (handed, ()) = tokio::join!(handed_over(&mut stream, b"a\r\n.\r\n"), async move {
                // Paused, the clock moves once the write failed.
                tokio::time::sleep(Duration::from_millis(1)).await;
                server.write_all(words.as_bytes()).await.expect("said");
            });
            assert_said(handed.expect_err(words), sentence, class, permanent);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_server_reading_on_is_heard_before_the_message_s_end() {
        let message = vec![b'a'; 1024 * 1024];
        for answer in ["250 ok", "552 5.3.4 too big"] {
            // Room for the whole message: no write ever waits.
            let (client, mut server) = duplex(2 * message.len());
            let (handed, heard) = tokio::join!(
                async { handed_over(&mut BufReader::new(client), &message).await },
                async {
                    server.read_u8().await.expect("the message begins");
                    let answer = format!("{answer}\r\n");
                    server.write_all(answer.as_bytes()).await.expect("answered");
                    let mut heard = Vec::new();
                    server.read_to_end(&mut heard).await.expect("closed");
                    heard.len()
                }
            );
            assert!(handed.is_err(), "{answer}");
            assert!(heard < message.len() / 2, "{answer}: {heard} bytes written");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_already_there_when_the_message_begins_accepts_nothing() {
        let (client, mut server) = duplex(64);
        let mut stream = BufReader::new(client);
        let both = b"354 go ahead\r\n250 ok\r\n";
        server.write_all(both).await.expect("answered");
        let data = hear(&mut stream, Step::Data).await.map(drop);
        data.expect("DATA is taken");
        let handed = handed_over(&mut stream, b"a\r\n.\r\n").await;
        let failed = handed.expect_err("nothing was handed over yet");
        let sentence = "answered the message with 250 before its end";
        assert_said(failed, sentence, OTHER, false);
    }

    #[tokio::test(start_paused = true)]
    async fn what_stands_behind_the_answer_is_left_to_the_next_mail() {
        let (client, mut server) = duplex(64);
        let mut stream = BufReader::new(client);
        let (handed, ()) = tokio::join!(handed_over(&mut stream, b"a\r\n.\r\n"), async {
            server
                .read_exact(&mut [0; 6])
                .await
                .expect("the whole message");
            let both = b"250 ok\r\n421 4.3.2 closing\r\n";
            server.write_all(both).await.expect("answered");
        });
        handed.expect("accepted");
        let next = hear(&mut stream, Step::Mail);
        let closing = within(Step::Mail, Duration::from_secs(1), next)
            .await
            .map(drop);
        let closing = closing.expect_err("the server is closing");
        assert!(closing.is_given_up(), "{closing}");
    }

    /// What a server heard of a mail it answered with `answer` before its end,
    /// reading on until the connection closed.
    async fn heard_of_a_cut_mail(
        stream: Either<DuplexStream, TlsStream<DuplexStream>>,
        mut server: impl AsyncRead + AsyncWrite + Unpin,
        answer: &str,
    ) -> String {
        let mail = Message::builder()
            .from("no-reply@acme.test".parse().expect("a mailbox"))
            .to("ada@home.test".parse().expect("a mailbox"))
            .body("a line\r\n".repeat(PIPE / 8))
            .expect("a mail");
        let session = SmtpSession {
            stream: BufReader::new(stream),
            offered: ServerInfo::default(),
            command_timeout: Duration::from_secs(1),
        };
        let taken = b"250 ok\r\n250 ok\r\n354 go ahead\r\n";
        server.write_all(taken).await.expect("answered");
        server.flush().await.expect("answered");
        let mut heard = Vec::with_capacity(4 * PIPE);
        let (sent, ()) = tokio::join!(session.send(&mail), async {
            // Paused, the clock moves once the pipe is full and the mail waits.
            tokio::time::sleep(Duration::from_millis(1)).await;
            // All that was written, so that what follows the cut has room.
            server
                .read_buf(&mut heard)
                .await
                .expect("the message begins");
            let answer = format!("{answer}\r\n");
            server.write_all(answer.as_bytes()).await.expect("answered");
            server.flush().await.expect("answered");
            // Under TLS, a connection closed amid a record is an error.
            server.read_to_end(&mut heard).await.ok();
        });
        assert!(sent.is_err(), "{answer}");
        String::from_utf8(heard).expect("ascii")
    }

    /// A server reading on would take a message ended for it as a whole one.
    #[tokio::test(start_paused = true)]
    async fn a_message_cut_short_is_never_ended() {
        let authority = TestAuthority::new();
        let acceptor = authority.server(&["localhost"]).acceptor(None);
        let connector = connector(&authority.client_tls()).expect("a connector");
        for answer in ["552 5.3.4 too big", "250 ok"] {
            let (client, server) = duplex(PIPE);
            let heard = heard_of_a_cut_mail(Either::Left(client), server, answer).await;
            assert!(heard.contains("DATA\r\n"), "{answer}: {heard}");
            assert!(heard.ends_with("QUIT\r\n"), "{answer}: {heard}");
            assert!(!heard.contains("\r\n.\r\n"), "{answer}: {heard}");

            // Under TLS the end is encrypted whole before the pipe takes it.
            let (client, server) = duplex(PIPE);
            let name = "localhost".try_into().expect("a name");
            let (client, server) =
                tokio::join!(connector.connect(name, client), acceptor.accept(server));
            let client = Either::Right(client.expect("a handshake"));
            let server = server.expect("a handshake");
            let heard = heard_of_a_cut_mail(client, server, answer).await;
            assert!(heard.ends_with("DATA\r\n"), "{answer}: {heard}");
        }
    }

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
