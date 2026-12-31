//! [`PostgresPeer`] — a Postgres in process, over TLS on an authority of the
//! test's own: it speaks the protocol and evaluates no SQL. What it answers is
//! scripted, and what each connection sent is recorded.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use nest_rs_database::__private::{DatabaseConfig, DatabasePool};
use nest_rs_testing::{TestAuthority, Upstream};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// The user, password and texts a test asserts nothing prints.
pub(crate) const MARKED_USER: &str = "marked-user";
pub(crate) const MARKED_PASSWORD: &str = "marked-password";
pub(crate) const MARKED: &str = "marked-by-the-server";
/// A server's words quoting what it was sent.
pub(crate) const QUOTING: &str = "refused for user \"marked-by-the-server\"";

/// A config on `url`, every other field its default.
pub(crate) fn config_at(url: String) -> DatabaseConfig {
    DatabaseConfig {
        url: url.into(),
        ..DatabaseConfig::default()
    }
}

pub(crate) fn pool_on(config: DatabaseConfig) -> DatabasePool {
    DatabasePool::new(&config).expect("a config that reads")
}

/// An `ErrorResponse`: its severity, code and message, `MARKED` as its detail and its hint.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Refusal {
    severity: &'static str,
    code: &'static str,
    message: &'static str,
    /// How many commands of its query are done before it: all but the last where nothing says.
    past: Option<usize>,
}

impl Refusal {
    /// A statement refused, its session going on.
    pub(crate) const fn error(code: &'static str) -> Self {
        Self {
            severity: "ERROR",
            code,
            message: MARKED,
            past: None,
        }
    }

    /// One the server ends the session with.
    pub(crate) const fn fatal(code: &'static str, message: &'static str) -> Self {
        Self {
            severity: "FATAL",
            code,
            message,
            past: None,
        }
    }

    /// One its whole server goes down with.
    pub(crate) const fn panic(code: &'static str) -> Self {
        Self {
            severity: "PANIC",
            ..Self::fatal(code, MARKED)
        }
    }

    /// The same, met once `done` commands of its query are.
    pub(crate) const fn past(self, done: usize) -> Self {
        Self {
            past: Some(done),
            ..self
        }
    }

    fn encoded(&self) -> Vec<u8> {
        let mut fields = Vec::new();
        for (kind, value) in [
            (b'S', self.severity),
            (b'V', self.severity),
            (b'C', self.code),
            (b'M', self.message),
            (b'D', MARKED),
            (b'H', MARKED),
            (b'n', "posts_pkey"),
        ] {
            fields.push(kind);
            fields.extend_from_slice(value.as_bytes());
            fields.push(0);
        }
        fields.push(0);
        message(b'E', &fields)
    }
}

/// What a client opening a connection meets.
#[derive(Clone)]
pub(crate) enum Login {
    Taken,
    /// Taken with this password alone, asked for in clear.
    Password(&'static str),
    Refused(Refusal),
    /// The startup message is read and never answered.
    Silent,
}

/// What a statement meets.
#[derive(Clone, Debug)]
pub(crate) enum Reply {
    /// It is done, under this command tag.
    Done(&'static str),
    /// This many commands of it are done, and nothing is said of the others.
    Short(usize),
    /// It is done this long after it was read.
    Late(Duration),
    /// Refused, the session going on, or ended where the refusal is worse than an error.
    Refused(Refusal),
    /// It is read, and the connection answers nothing from then on.
    Silent,
    /// The socket is closed once it is read, the first time alone.
    Lost,
    /// Its end is said with no body, on which sqlx panics.
    Bodiless,
}

/// What the peer answers, moved by the test as it runs.
#[derive(Clone)]
pub(crate) struct Script {
    /// Whether it answers `S` to a client asking for TLS.
    pub(crate) encrypts: bool,
    pub(crate) login: Login,
    /// How long after its startup message a client is answered.
    pub(crate) login_after: Duration,
    /// The version it says it is, as a client is let in.
    pub(crate) version: &'static str,
    /// What it says its `statement_timeout` is, in milliseconds.
    pub(crate) bound: &'static str,
    /// Whether it answers a `Sync`, which asks whether it still answers.
    pub(crate) answers_sync: bool,
    /// What a statement holding this text meets; any other is done.
    pub(crate) replies: Vec<(&'static str, Reply)>,
}

/// What one connection sent.
#[derive(Clone, Debug, Default)]
pub(crate) struct Heard {
    /// The startup parameters, in the order they were sent.
    pub(crate) startup: Vec<(String, String)>,
    /// The password it was asked for.
    pub(crate) password: Option<String>,
    /// The tag of each message since it was let in.
    pub(crate) tags: Vec<char>,
    /// The text of each simple query.
    pub(crate) queries: Vec<String>,
}

impl Heard {
    pub(crate) fn parameter(&self, name: &str) -> Option<&str> {
        self.startup
            .iter()
            .find(|(sent, _)| sent == name)
            .map(|(_, value)| value.as_str())
    }
}

struct Shared {
    script: Mutex<Script>,
    heard: Mutex<Vec<Heard>>,
    accepted: AtomicUsize,
}

pub(crate) struct PostgresPeer {
    shared: Arc<Shared>,
    authority: tempfile::NamedTempFile,
    port: u16,
}

impl PostgresPeer {
    /// One whose certificate the client trusts through the URL.
    pub(crate) async fn start() -> Self {
        let authority = TestAuthority::new();
        Self::presenting(&authority, None).await
    }

    /// One presenting a certificate `authority` issued, asking for one of
    /// `clients` where it names them.
    pub(crate) async fn presenting(
        authority: &TestAuthority,
        clients: Option<&TestAuthority>,
    ) -> Self {
        let trusted = tempfile::NamedTempFile::new().expect("a file for the authority");
        std::fs::write(trusted.path(), authority.pem()).expect("the authority's certificate");
        let acceptor = authority
            .server(&["127.0.0.1", "localhost"])
            .acceptor(clients);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let shared = Arc::new(Shared {
            script: Mutex::new(Script {
                encrypts: true,
                login: Login::Taken,
                login_after: Duration::ZERO,
                version: "18.6",
                bound: "15000",
                answers_sync: true,
                replies: Vec::new(),
            }),
            heard: Mutex::default(),
            accepted: AtomicUsize::new(0),
        });
        let serving = Arc::clone(&shared);
        tokio::spawn(async move {
            let double = Upstream::postgres("127.0.0.1", port);
            while let Ok((mut socket, _)) = listener.accept().await {
                // Its reply else waits for the client to acknowledge its handshake.
                socket.set_nodelay(true).expect("a socket's option");
                let (acceptor, shared) = (acceptor.clone(), Arc::clone(&serving));
                shared.accepted.fetch_add(1, Ordering::Relaxed);
                let double = double.clone();
                tokio::spawn(async move {
                    // A client that went away ends its connection, and no test.
                    if !locked(&shared.script).encrypts {
                        let _ = socket.read_exact(&mut [0; 8]).await;
                        let _ = socket.write_all(b"N").await;
                    } else if let Some(mut client) = double.accept(socket, &acceptor).await {
                        let _ = shared.serve(&mut client).await;
                    }
                });
            }
        });
        Self {
            shared,
            authority: trusted,
            port,
        }
    }

    /// The URL verifying this peer's certificate.
    pub(crate) fn url(&self) -> String {
        format!(
            "{}?sslrootcert={}",
            self.url_naming_no_authority(),
            self.authority.path().display()
        )
    }

    pub(crate) fn url_naming_no_authority(&self) -> String {
        format!(
            "postgres://{MARKED_USER}:{MARKED_PASSWORD}@127.0.0.1:{}/app",
            self.port
        )
    }

    pub(crate) fn endpoint(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// A config on this peer, every other field its default.
    pub(crate) fn config(&self) -> DatabaseConfig {
        config_at(self.url())
    }

    pub(crate) fn pool(&self) -> DatabasePool {
        pool_on(self.config())
    }

    pub(crate) fn script(&self, change: impl FnOnce(&mut Script)) {
        change(&mut locked(&self.shared.script));
    }

    /// How many sockets it accepted, whatever came of each.
    pub(crate) fn accepted(&self) -> usize {
        self.shared.accepted.load(Ordering::Relaxed)
    }

    /// What each connection sent, in the order they were accepted.
    pub(crate) fn heard(&self) -> Vec<Heard> {
        locked(&self.shared.heard).clone()
    }
}

fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One message: its tag, then its length, which counts itself.
fn message(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 4).expect("a short message");
    let mut message = vec![tag];
    message.extend_from_slice(&length.to_be_bytes());
    message.extend_from_slice(body);
    message
}

/// One message's body, its length read first.
async fn body(client: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Vec<u8>> {
    let length = client.read_u32().await?;
    let mut body = vec![0; usize::try_from(length).unwrap_or(0).saturating_sub(4)];
    client.read_exact(&mut body).await?;
    Ok(body)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .to_owned()
}

/// It awaits a query, and says of no transaction: no test here runs on one's state.
fn ready() -> Vec<u8> {
    message(b'Z', b"I")
}

fn complete(tag: &str) -> Vec<u8> {
    message(b'C', &[tag.as_bytes(), &[0]].concat())
}

/// The commands of `query` that stand before its last.
fn before(query: &str) -> usize {
    query.matches("; ").count()
}

/// One row of one `int8` column.
fn row(value: &str) -> Vec<u8> {
    const INT8: u32 = 20;
    let mut described = 1_u16.to_be_bytes().to_vec();
    described.extend_from_slice(b"setting\0");
    described.extend_from_slice(&0_u32.to_be_bytes());
    described.extend_from_slice(&0_u16.to_be_bytes());
    described.extend_from_slice(&INT8.to_be_bytes());
    described.extend_from_slice(&(-1_i16).to_be_bytes());
    described.extend_from_slice(&(-1_i32).to_be_bytes());
    described.extend_from_slice(&0_u16.to_be_bytes());
    let mut data = 1_u16.to_be_bytes().to_vec();
    data.extend_from_slice(
        &u32::try_from(value.len())
            .expect("a short value")
            .to_be_bytes(),
    );
    data.extend_from_slice(value.as_bytes());
    [message(b'T', &described), message(b'D', &data)].concat()
}

impl Shared {
    async fn serve(
        &self,
        client: &mut (impl AsyncRead + AsyncWrite + Unpin),
    ) -> std::io::Result<()> {
        let startup = body(client).await?;
        // Past the protocol's version, names and values, each ended by a zero.
        let parameters: Vec<String> = startup[4..].split(|byte| *byte == 0).map(text).collect();
        let index = {
            let mut heard = locked(&self.heard);
            heard.push(Heard {
                startup: parameters
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .filter(|pair| !pair[0].is_empty())
                    .map(|pair| (pair[0].clone(), pair[1].clone()))
                    .collect(),
                ..Heard::default()
            });
            heard.len() - 1
        };
        if !self.let_in(client, index).await? {
            return client.shutdown().await;
        }
        let mut silent = false;
        loop {
            let tag = client.read_u8().await?;
            let sent = body(client).await?;
            self.hear(index, |heard| heard.tags.push(char::from(tag)));
            match tag {
                b'X' => return client.shutdown().await,
                b'S' if !silent && locked(&self.script).answers_sync => {
                    client.write_all(&ready()).await?
                }
                b'Q' => {
                    let query = text(&sent);
                    let reply = self.reply(&query);
                    self.hear(index, |heard| heard.queries.push(query.clone()));
                    let answer = match reply {
                        Reply::Lost => {
                            self.forget(&query);
                            return client.shutdown().await;
                        }
                        Reply::Bodiless => message(b'Z', b""),
                        Reply::Silent => {
                            silent = true;
                            continue;
                        }
                        Reply::Refused(refusal) => {
                            let done = refusal.past.unwrap_or_else(|| before(&query));
                            let answer = [complete("DONE").repeat(done), refusal.encoded()];
                            if refusal.severity != "ERROR" {
                                client.write_all(&answer.concat()).await?;
                                return client.shutdown().await;
                            }
                            answer.concat()
                        }
                        Reply::Done(_) if query.contains("pg_settings") => {
                            let bound = locked(&self.script).bound;
                            [row(bound), complete("SELECT 1")].concat()
                        }
                        Reply::Short(done) => complete("DONE").repeat(done),
                        Reply::Done(tag) => complete(tag).repeat(before(&query) + 1),
                        Reply::Late(by) => {
                            tokio::time::sleep(by).await;
                            complete("LATE").repeat(before(&query) + 1)
                        }
                    };
                    client.write_all(&[answer, ready()].concat()).await?;
                }
                _ => {}
            }
            client.flush().await?;
        }
    }

    fn hear(&self, index: usize, note: impl FnOnce(&mut Heard)) {
        note(&mut locked(&self.heard)[index]);
    }

    /// Whether the client on connection `index` is let in, answered either way.
    async fn let_in(
        &self,
        client: &mut (impl AsyncRead + AsyncWrite + Unpin),
        index: usize,
    ) -> std::io::Result<bool> {
        let (login, after) = {
            let script = locked(&self.script);
            (script.login.clone(), script.login_after)
        };
        if !after.is_zero() {
            tokio::time::sleep(after).await;
        }
        let refusal = match login {
            Login::Taken => None,
            Login::Password(taken) => {
                client
                    .write_all(&message(b'R', &3_u32.to_be_bytes()))
                    .await?;
                client.flush().await?;
                client.read_u8().await?;
                let given = text(&body(client).await?);
                let refused = given != taken;
                self.hear(index, |heard| heard.password = Some(given));
                refused.then_some(Refusal::fatal("28P01", QUOTING))
            }
            Login::Refused(refusal) => Some(refusal),
            Login::Silent => {
                client.read_to_end(&mut Vec::new()).await?;
                return Ok(false);
            }
        };
        let answer = match &refusal {
            Some(refusal) => refusal.encoded(),
            None => {
                let version = locked(&self.script).version;
                let version = ["server_version\0", version, "\0"].concat();
                let version = message(b'S', version.as_bytes());
                [message(b'R', &0_u32.to_be_bytes()), version, ready()].concat()
            }
        };
        client.write_all(&answer).await?;
        client.flush().await?;
        Ok(refusal.is_none())
    }

    /// Answer `query` as any other from now on.
    fn forget(&self, query: &str) {
        locked(&self.script)
            .replies
            .retain(|(text, _)| !query.contains(text));
    }

    fn reply(&self, query: &str) -> Reply {
        locked(&self.script)
            .replies
            .iter()
            .find(|(text, _)| query.contains(text))
            .map_or(Reply::Done("SELECT 0"), |(_, reply)| reply.clone())
    }
}
