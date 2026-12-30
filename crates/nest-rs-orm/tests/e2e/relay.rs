//! [`Relay`] — a double between a run and the suite's Postgres, which can leave the run's
//! session without an answer: its socket still open, a server that vanished, or closed, a network
//! that did.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs_testing::{TestAuthority, Upstream, url_at};
use sqlx::postgres::PgConnectOptions;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

pub(crate) struct Relay {
    url: String,
    /// Its file is read by every connection.
    _authority: tempfile::NamedTempFile,
    accepted: Arc<AtomicUsize>,
    silence: Arc<Notify>,
    cut: Arc<Notify>,
    accepting: JoinHandle<()>,
}

impl Relay {
    /// In front of the server of `url`.
    pub(crate) async fn start(url: &str) -> Self {
        let authority = TestAuthority::new();
        let file = tempfile::NamedTempFile::new().expect("a file");
        std::fs::write(file.path(), authority.pem()).expect("the authority's certificate");
        let acceptor = authority.server(&["127.0.0.1"]).acceptor(None);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let at = url_at(url, listener.local_addr().expect("its address"));
        let separator = if at.contains('?') { '&' } else { '?' };
        let server: PgConnectOptions = url.parse().expect("the suite's URL");
        let postgres = Upstream::postgres(server.get_host(), server.get_port());
        let accepted = Arc::new(AtomicUsize::new(0));
        let (silence, cut) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let (count, silenced, ended) = (
            Arc::clone(&accepted),
            Arc::clone(&silence),
            Arc::clone(&cut),
        );
        let accepting = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                // The first a run dials is its session.
                let session = count.fetch_add(1, Ordering::Relaxed) == 0;
                let (acceptor, postgres) = (acceptor.clone(), postgres.clone());
                let (silenced, ended) = (Arc::clone(&silenced), Arc::clone(&ended));
                tokio::spawn(async move {
                    let Some((mut client, mut server)) = postgres.bridge(client, &acceptor).await
                    else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
                        () = silenced.notified(), if session => std::future::pending().await,
                        () = ended.notified(), if session => {}
                    }
                });
            }
        });
        Self {
            url: format!("{at}{separator}sslrootcert={}", file.path().display()),
            _authority: file,
            accepted,
            silence,
            cut,
            accepting,
        }
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// How many connections it took.
    pub(crate) fn accepted(&self) -> usize {
        self.accepted.load(Ordering::Relaxed)
    }

    /// Nothing more is relayed on the run's session, which stays open. Others are.
    pub(crate) fn silence(&self) {
        self.silence.notify_one();
    }

    /// The run's session is closed on it, and what it was sent goes on.
    pub(crate) fn cut(&self) {
        self.cut.notify_one();
    }

    /// No other connection is taken.
    pub(crate) fn close(&self) {
        self.accepting.abort();
    }
}
