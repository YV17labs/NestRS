//! The occurrence lock `SeaOrmScheduleModule` binds, against Postgres: [`lock`]
//! for its claims, [`module`] for the scheduler running over it — through an
//! outage and a lost answer, on exactly the grants its page prescribes — and
//! what the binding refuses at boot. The double both files reach Postgres
//! through sits here.

mod lock;
mod module;

use std::time::{Duration, Instant};

use nest_rs_testing::EphemeralDatabase;
use sea_orm::sqlx::postgres::PgConnectOptions;
use sea_orm::{DatabaseConnection, DbErr, RuntimeErr, SqlxError};
use sea_orm_migration::{MigrationTrait, MigratorTrait};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::watch;

/// The lock's table and nothing else.
pub(crate) struct ClaimsMigrator;

impl MigratorTrait for ClaimsMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(nest_rs_seaorm::ScheduleClaimsMigration)]
    }
}

/// A database of the test's own, holding the lock's table.
pub(crate) async fn claims_database() -> EphemeralDatabase {
    EphemeralDatabase::create::<ClaimsMigrator>()
        .await
        .expect("a database of the test's own, holding the claims table")
}

/// How long a test waits for what a live Postgres or scheduler is about to do:
/// a regression's bound, never a pace.
pub(crate) const WITHIN: Duration = Duration::from_secs(20);

/// What a double in front of Postgres does with what it relays.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Relay {
    /// Every byte, both ways, as it comes.
    Through,
    /// Nothing: every connection is cut once its handshakes are done — Postgres
    /// gone.
    Severed,
    /// What the pool sends reaches Postgres, which runs it; what Postgres
    /// answers is held until the relay goes through again, in order — a
    /// statement that ran while its answer was lost to its caller.
    Holding,
    /// What the pool sends reaches Postgres, which runs it; what Postgres answers
    /// on a connection relayed meanwhile is dropped, and that connection hears
    /// nothing more, whatever the relay says next: a peer silent for good, as
    /// behind a failover or a dropped NAT entry. A connection opened once the
    /// relay goes through again is relayed.
    Discarding,
}

/// The longest marker a double watches for; what it relayed last is kept up to
/// it.
const MARKER_MAX: usize = 256;

/// What a test set the double to.
struct DoubleState {
    relay: watch::Sender<Relay>,
    /// The bytes whose passing starts a hold, until they pass.
    held_from: std::sync::Mutex<Option<Vec<u8>>>,
}

impl DoubleState {
    /// Relay as `relay` says and watch for no marker: one not yet met is
    /// forgotten, or the statement carrying it next would start a hold nothing
    /// ends.
    fn replace(&self, relay: Relay) {
        let mut held_from = self.held_from.lock().expect("no holder panicked");
        *held_from = None;
        self.relay.send_replace(relay);
    }

    /// Start holding once the marker watched for ends in the last `read` bytes
    /// of `sent`, and watch no more: one that passed before the watch began is
    /// an earlier statement's.
    fn hold_if_met(&self, sent: &[u8], read: usize) {
        let mut held_from = self.held_from.lock().expect("no holder panicked");
        if held_from.as_ref().is_some_and(|marker| {
            let from = sent.len().saturating_sub(read + marker.len() - 1);
            sent[from..]
                .windows(marker.len())
                .any(|window| window == marker)
        }) {
            *held_from = None;
            self.relay.send_replace(Relay::Holding);
        }
    }
}

/// A double between a replica's pool and the suite's Postgres, relaying what
/// [`Relay`] says. It ends TLS on both sides — the test authority's
/// certificate to the pool, the system's trust to Postgres — so what it cuts or
/// holds back is the protocol's bytes.
pub(crate) struct PostgresDouble {
    address: std::net::SocketAddr,
    authority: tempfile::NamedTempFile,
    state: std::sync::Arc<DoubleState>,
}

impl PostgresDouble {
    pub(crate) async fn start(database: &EphemeralDatabase) -> Self {
        let authority = nest_rs_testing::TestAuthority::new();
        let root = tempfile::NamedTempFile::new().expect("a file for the authority");
        std::fs::write(root.path(), authority.pem()).expect("the authority's certificate");
        let acceptor = authority.server(&["127.0.0.1", "localhost"]).acceptor(None);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
        let address = listener.local_addr().expect("its address");
        let server: PgConnectOptions = database.url().parse().expect("the suite's Postgres URL");
        let postgres = nest_rs_testing::Upstream::postgres(server.get_host(), server.get_port());
        let state = std::sync::Arc::new(DoubleState {
            relay: watch::channel(Relay::Through).0,
            held_from: std::sync::Mutex::new(None),
        });
        let watching = state.relay.subscribe();
        let shared = state.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let (acceptor, postgres, watching, state) = (
                    acceptor.clone(),
                    postgres.clone(),
                    watching.clone(),
                    shared.clone(),
                );
                tokio::spawn(async move {
                    let Some((client, server)) = postgres.bridge(client, &acceptor).await else {
                        return;
                    };
                    relaying(client, server, watching, state).await;
                });
            }
        });
        Self {
            address,
            authority: root,
            state,
        }
    }

    /// `database`'s URL, at the double's address, verifying its certificate.
    pub(crate) fn url(&self, database: &EphemeralDatabase) -> String {
        let base = nest_rs_testing::url_at(database.url(), self.address);
        let separator = if base.contains('?') { '&' } else { '?' };
        format!(
            "{base}{separator}sslmode=verify-full&sslrootcert={}",
            self.authority.path().display()
        )
    }

    /// Relay as `relay` says from now on, forgetting a marker
    /// [`hold_from`](Self::hold_from) watches for that the pool has not sent.
    pub(crate) fn set(&self, relay: Relay) {
        self.state.replace(relay);
    }

    /// Relay on until the pool sends `marker`, then hold as [`Relay::Holding`]
    /// from that message on, unless [`set`](Self::set) is called first: what is
    /// held back is the answer to the statement carrying it, where
    /// `set(Relay::Holding)` holds whatever the pool had in flight, its release
    /// ping as soon as a claim.
    pub(crate) fn hold_from(&self, marker: &str) {
        assert!(
            (1..=MARKER_MAX).contains(&marker.len()),
            "a marker of 1 to {MARKER_MAX} bytes"
        );
        *self.state.held_from.lock().expect("no holder panicked") =
            Some(marker.as_bytes().to_vec());
    }
}

async fn relaying<C, S>(
    client: C,
    server: S,
    relay: watch::Receiver<Relay>,
    state: std::sync::Arc<DoubleState>,
) where
    C: AsyncRead + AsyncWrite + Unpin,
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (mut asked, mut answering) = tokio::io::split(client);
    let (mut answered, mut asking) = tokio::io::split(server);
    let asks = async {
        let mut bytes = [0_u8; 8192];
        let mut sent = Vec::new();
        while let Ok(read @ 1..) = asked.read(&mut bytes).await {
            // Set before the bytes are forwarded, so the answer to them is the first one held.
            sent.extend_from_slice(&bytes[..read]);
            state.hold_if_met(&sent, read);
            sent.drain(..sent.len().saturating_sub(MARKER_MAX));
            if asking.write_all(&bytes[..read]).await.is_err() || asking.flush().await.is_err() {
                return;
            }
        }
    };
    let mut released = relay.clone();
    let answers = async {
        let mut bytes = [0_u8; 8192];
        let mut silent = false;
        while let Ok(read @ 1..) = answered.read(&mut bytes).await {
            silent |= *released.borrow() == Relay::Discarding;
            if silent {
                continue;
            }
            if released
                .wait_for(|relay| *relay == Relay::Through)
                .await
                .is_err()
                || answering.write_all(&bytes[..read]).await.is_err()
                || answering.flush().await.is_err()
            {
                return;
            }
        }
    };
    let mut cut = relay;
    tokio::select! {
        () = asks => {}
        () = answers => {}
        _ = cut.wait_for(|relay| *relay == Relay::Severed) => {}
    }
}

/// A pool of one connection to `url`, lent without a ping first, waiting a
/// second at most for the connection and Postgres `statement` for a statement.
pub(crate) async fn pool_pinged_never_at(url: String, statement: Duration) -> DatabaseConnection {
    let mut options = crate::harness::options(url);
    options
        .max_connections(1)
        .test_before_acquire(false)
        .connect_timeout(Duration::from_secs(1))
        .statement_timeout(statement);
    // A process held up spends that second on the dial alone.
    let opened_by = Instant::now() + WITHIN;
    loop {
        match sea_orm::Database::connect(options.clone()).await {
            Ok(pool) => return pool,
            Err(DbErr::Conn(RuntimeErr::SqlxError(met)))
                if matches!(*met, SqlxError::PoolTimedOut) && Instant::now() < opened_by => {}
            Err(refused) => panic!("the pool of one connection opens: {refused}"),
        }
    }
}

/// [`pool_pinged_never_at`] reaching `database` through `double`.
pub(crate) async fn pool_pinged_never_bounded(
    double: &PostgresDouble,
    database: &EphemeralDatabase,
    statement: Duration,
) -> DatabaseConnection {
    pool_pinged_never_at(double.url(database), statement).await
}

/// [`pool_pinged_never_bounded`], Postgres bounding a statement to a second.
pub(crate) async fn pool_pinged_never(
    double: &PostgresDouble,
    database: &EphemeralDatabase,
) -> DatabaseConnection {
    pool_pinged_never_bounded(double, database, Duration::from_secs(1)).await
}

/// A double set again watches for no marker: the statement carrying one armed
/// earlier starts no hold.
#[test]
fn a_double_set_again_forgets_the_marker_it_watched_for() {
    let state = DoubleState {
        relay: watch::channel(Relay::Through).0,
        held_from: std::sync::Mutex::new(None),
    };
    let arm = || *state.held_from.lock().expect("no holder panicked") = Some(b"holder".to_vec());

    arm();
    state.hold_if_met(b"holder", 6);
    assert!(
        *state.relay.borrow() == Relay::Holding,
        "a marker met holds"
    );

    state.replace(Relay::Through);
    arm();
    state.replace(Relay::Through);
    state.hold_if_met(b"holder", 6);
    assert!(
        *state.relay.borrow() == Relay::Through,
        "a marker forgotten holds nothing"
    );
}
