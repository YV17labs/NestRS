//! [`SmtpPeer`] — the mail server an SMTP transport under test dials: a loopback
//! peer answering each verb from its script, else as a server accepting every
//! mail does, and keeping what it was told.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nest_rs_testing::TestCertificate;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;

/// What a session is asked before its first command: the greeting.
pub(crate) const CONNECT: &str = "CONNECT";
/// What a session is asked once a message ended.
pub(crate) const MESSAGE: &str = "MESSAGE";
/// What a session is asked at each line of a message, which it answers nothing
/// unless scripted.
pub(crate) const LINE: &str = "LINE";

/// What signs a session in.
const ACCEPTED: &str = "235 2.7.0 accepted";

/// A mail server on loopback, scripted verb by verb.
pub(crate) struct SmtpPeer {
    port: u16,
    scheme: &'static str,
    query: &'static str,
    state: Arc<State>,
}

/// A mail the peer accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Accepted {
    /// The reverse-path, as `MAIL` said it.
    pub(crate) from: String,
    /// Each recipient accepted, as `RCPT` said it.
    pub(crate) to: Vec<String>,
    /// The message, its dots unstuffed.
    pub(crate) data: String,
}

enum Step {
    Reply(String),
    Silence,
    HangUp,
}

struct State {
    script: Mutex<HashMap<String, VecDeque<Step>>>,
    held: Mutex<Vec<String>>,
    /// Closed once released: a closed semaphore wakes every answer waiting on
    /// it, and each one that comes after.
    released: Semaphore,
    extensions: Mutex<Vec<String>>,
    offers_starttls: bool,
    sessions: Mutex<Vec<Vec<String>>>,
    messages: Mutex<Vec<Accepted>>,
}

impl SmtpPeer {
    /// A peer speaking TLS from its first byte.
    pub(crate) async fn implicit_tls(certificate: &TestCertificate) -> Self {
        Self::listening("smtps", "", Some((certificate.acceptor(None), true))).await
    }

    /// A peer offering STARTTLS.
    pub(crate) async fn starttls(certificate: &TestCertificate) -> Self {
        Self::listening("smtp", "", Some((certificate.acceptor(None), false))).await
    }

    /// A peer speaking no TLS and offering none.
    pub(crate) async fn plaintext() -> Self {
        Self::listening("smtp", "?tls=none", None).await
    }

    async fn listening(
        scheme: &'static str,
        query: &'static str,
        tls: Option<(TlsAcceptor, bool)>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback port");
        let port = listener.local_addr().expect("its address").port();
        let state = Arc::new(State {
            script: Mutex::default(),
            held: Mutex::default(),
            released: Semaphore::new(0),
            extensions: Mutex::new(
                ["8BITMIME", "SMTPUTF8", "AUTH PLAIN LOGIN"]
                    .map(str::to_owned)
                    .to_vec(),
            ),
            offers_starttls: matches!(tls, Some((_, false))),
            sessions: Mutex::default(),
            messages: Mutex::default(),
        });
        let served = Arc::clone(&state);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                // Its reply else waits for the client to acknowledge its handshake.
                stream.set_nodelay(true).expect("a socket's option");
                let session = {
                    let mut sessions = lock(&served.sessions);
                    sessions.push(Vec::new());
                    sessions.len() - 1
                };
                tokio::spawn(serve(Arc::clone(&served), session, stream, tls.clone()));
            }
        });
        Self {
            port,
            scheme,
            query,
            state,
        }
    }

    /// The URL a transport names this peer by.
    pub(crate) fn url(&self) -> String {
        format!("{}://localhost:{}{}", self.scheme, self.port, self.query)
    }

    /// The loopback port it listens on.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// Answer the next `verb` left unscripted with `reply`, as written, its last
    /// line ending added.
    pub(crate) fn answers(&self, verb: &str, reply: &str) {
        self.next(verb, Step::Reply(reply.to_owned()));
    }

    /// Leave the next `verb` without an answer, the connection open.
    pub(crate) fn falls_silent(&self, verb: &str) {
        self.next(verb, Step::Silence);
    }

    /// Close the connection on the next `verb`.
    pub(crate) fn hangs_up(&self, verb: &str) {
        self.next(verb, Step::HangUp);
    }

    /// Hold every answer to `verb` back until the peer is released.
    pub(crate) fn hold(&self, verb: &str) {
        lock(&self.state.held).push(verb.to_owned());
    }

    /// Let go of every answer held back, those already waiting and those to come.
    pub(crate) fn release(&self) {
        self.state.released.close();
    }

    /// Offer `extensions` alone, STARTTLS aside.
    pub(crate) fn extensions(&self, extensions: &[&str]) {
        *lock(&self.state.extensions) = extensions.iter().map(|it| (*it).to_owned()).collect();
    }

    /// Whether every step scripted for `verb` was played.
    pub(crate) fn taken(&self, verb: &str) -> bool {
        lock(&self.state.script)
            .get(verb)
            .is_none_or(VecDeque::is_empty)
    }

    /// How many connections it accepted.
    pub(crate) fn connections(&self) -> usize {
        lock(&self.state.sessions).len()
    }

    /// Every command line each session sent, message text left out.
    pub(crate) fn commands(&self) -> Vec<Vec<String>> {
        lock(&self.state.sessions).clone()
    }

    /// Every mail accepted, in order.
    pub(crate) fn messages(&self) -> Vec<Accepted> {
        lock(&self.state.messages).clone()
    }

    fn next(&self, verb: &str, step: Step) {
        lock(&self.state.script)
            .entry(verb.to_owned())
            .or_default()
            .push_back(step);
    }
}

impl State {
    /// What to answer `verb`: its next scripted reply, else `usual`. `None`
    /// closes the connection.
    async fn answer(&self, verb: &str, usual: &str) -> Option<String> {
        let step = lock(&self.script)
            .get_mut(verb)
            .and_then(VecDeque::pop_front);
        if lock(&self.held).iter().any(|held| held == verb) {
            // Closed, never handed a permit: its one answer is the release.
            self.released.acquire().await.map(drop).ok();
        }
        match step {
            None => Some(usual.to_owned()),
            Some(Step::Reply(reply)) => Some(reply),
            Some(Step::Silence) => std::future::pending().await,
            Some(Step::HangUp) => None,
        }
    }

    fn offered(&self, encrypted: bool) -> String {
        let mut lines = vec!["localhost".to_owned()];
        lines.extend(lock(&self.extensions).iter().cloned());
        if self.offers_starttls && !encrypted {
            lines.push("STARTTLS".to_owned());
        }
        let last = lines.len() - 1;
        lines
            .iter()
            .enumerate()
            .map(|(at, line)| format!("250{}{line}", if at == last { " " } else { "-" }))
            .collect::<Vec<_>>()
            .join("\r\n")
    }
}

async fn serve(
    state: Arc<State>,
    session: usize,
    stream: TcpStream,
    tls: Option<(TlsAcceptor, bool)>,
) {
    let Some(greeting) = state.answer(CONNECT, "220 localhost ESMTP").await else {
        return;
    };
    match tls {
        Some((acceptor, true)) => {
            if let Ok(stream) = acceptor.accept(stream).await {
                converse(&state, session, stream, Some(greeting), true).await;
            }
        }
        Some((acceptor, false)) => {
            let Some(stream) = converse(&state, session, stream, Some(greeting), false).await
            else {
                return;
            };
            if let Ok(stream) = acceptor.accept(stream).await {
                converse(&state, session, stream, None, true).await;
            }
        }
        None => {
            converse(&state, session, stream, Some(greeting), false).await;
        }
    }
}

/// One conversation, answering the stream it ran on where STARTTLS ended it.
async fn converse<S: AsyncRead + AsyncWrite + Unpin>(
    state: &State,
    session: usize,
    stream: S,
    greeting: Option<String>,
    encrypted: bool,
) -> Option<S> {
    let mut stream = BufReader::new(stream);
    if let Some(greeting) = greeting {
        say(&mut stream, &greeting).await?;
    }
    let mut from = String::new();
    let mut to: Vec<String> = Vec::new();
    loop {
        let line = heard(&mut stream).await?;
        lock(&state.sessions)[session].push(line.clone());
        let verb = line
            .split([' ', ':'])
            .next()
            .unwrap_or_default()
            .to_uppercase();
        let usual = match verb.as_str() {
            "EHLO" => state.offered(encrypted),
            "STARTTLS" => "220 go ahead".to_owned(),
            // A mechanism alone waits for its response.
            "AUTH" if line.ends_with(" LOGIN") => "334 VXNlcm5hbWU6".to_owned(),
            "AUTH" if line.split(' ').count() == 2 => "334 ".to_owned(),
            "AUTH" => ACCEPTED.to_owned(),
            "DATA" => "354 go ahead".to_owned(),
            "QUIT" => "221 2.0.0 bye".to_owned(),
            _ => "250 2.0.0 ok".to_owned(),
        };
        let mut reply = state.answer(&verb, &usual).await?;
        say(&mut stream, &reply).await?;
        let accepted = reply.starts_with('2');
        match verb.as_str() {
            "STARTTLS" if accepted => return Some(stream.into_inner()),
            "AUTH" => {
                let mut password = line.ends_with(" LOGIN");
                while reply.starts_with("334") {
                    let line = heard(&mut stream).await?;
                    lock(&state.sessions)[session].push(line);
                    let next = if std::mem::take(&mut password) {
                        "334 UGFzc3dvcmQ6"
                    } else {
                        ACCEPTED
                    };
                    reply = state.answer("AUTH", next).await?;
                    say(&mut stream, &reply).await?;
                }
            }
            "MAIL" if accepted => from = path(&line),
            "RCPT" if accepted => to.push(path(&line)),
            "DATA" if reply.starts_with('3') => {
                let mut data = String::new();
                loop {
                    let line = heard(&mut stream).await?;
                    if line == "." {
                        break;
                    }
                    let early = state.answer(LINE, "").await?;
                    if !early.is_empty() {
                        say(&mut stream, &early).await?;
                    }
                    data.push_str(line.strip_prefix('.').unwrap_or(&line));
                    data.push_str("\r\n");
                }
                let reply = state.answer(MESSAGE, "250 2.0.0 queued").await?;
                if reply.starts_with('2') {
                    lock(&state.messages).push(Accepted {
                        from: from.clone(),
                        to: std::mem::take(&mut to),
                        data,
                    });
                }
                to.clear();
                say(&mut stream, &reply).await?;
            }
            "QUIT" => return None,
            _ => {}
        }
    }
}

/// The address between the brackets of a `MAIL` or `RCPT` line.
fn path(line: &str) -> String {
    line.split_once('<')
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(path, _)| path.to_owned())
        .unwrap_or_default()
}

/// The next line, its ending dropped, or `None` once the client left.
async fn heard<S: AsyncRead + Unpin>(stream: &mut BufReader<S>) -> Option<String> {
    let mut line = Vec::new();
    match stream.read_until(b'\n', &mut line).await {
        Ok(read) if read > 0 && line.ends_with(b"\n") => Some(
            String::from_utf8_lossy(&line)
                .trim_end_matches(['\r', '\n'])
                .to_owned(),
        ),
        _ => None,
    }
}

async fn say<S: AsyncWrite + Unpin>(stream: &mut S, reply: &str) -> Option<()> {
    stream
        .write_all(format!("{reply}\r\n").as_bytes())
        .await
        .ok()?;
    stream.flush().await.ok()
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}
