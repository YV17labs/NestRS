//! [`DatabasePool`] — the connections to the one database a binary opens.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::join_all;
use nest_rs_config::ConfigError;
use nest_rs_core::connection_pool::{self, ConnectionPool, PoolConnections};
use nest_rs_core::{SHUTDOWN_SETTLE_TIMEOUT, error_message, within};
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::config::DatabaseConfig;
use crate::connection::Connection;
use crate::dialer::{Dialer, retried};
use crate::engine_error::{EngineError, ErrorClass};
use crate::lease::Lease;
use crate::target::DATABASE;

/// How long after its last answer a connection is lent without being asked whether
/// it still answers, how long it is given to say so, and how long a dial goes on once
/// its caller is gone.
const ASK: Duration = Duration::from_secs(1);
/// How long a connection stays unused, and how long it lives: sqlx's own defaults.
const IDLE: Duration = Duration::from_secs(10 * 60);
const LIFETIME: Duration = Duration::from_secs(30 * 60);

/// A place in the pool, free once all that share it are done: a caller, and the dial made for it.
pub(crate) type Place = Arc<OwnedSemaphorePermit>;

/// The pool of connections to an app's database.
///
/// It is the framework's until the ORM that runs on it is handed to apps, so no
/// path an app writes reaches it:
///
/// ```compile_fail,E0432
/// use nest_rs_database::DatabasePool;
/// ```
#[derive(Clone)]
pub struct DatabasePool(Arc<Shared>);

/// What every handle on one pool shares.
///
/// A place is held by each connection lent, dialled or told goodbye, and one is
/// dialled only where none is idle, so the places bound what is open. One given back
/// is idle before its place is freed.
pub(crate) struct Shared {
    pub(crate) dialer: Dialer,
    name: String,
    places: Arc<Semaphore>,
    /// The one used last at the end.
    idle: Mutex<Vec<Connection>>,
    closing: CancellationToken,
    /// The ends of transactions, which no caller cuts.
    settles: TaskTracker,
    waiting: AtomicU64,
    timeouts: AtomicU64,
}

impl Shared {
    /// `answer`, or that the pool closed as soon as it does: nothing it was doing
    /// goes on.
    pub(crate) async fn until_closed<T>(
        &self,
        answer: impl Future<Output = Result<T, EngineError>>,
    ) -> Result<T, EngineError> {
        tokio::select! {
            biased;
            () = self.closing.cancelled() => Err(EngineError::closed()),
            answer = answer => answer,
        }
    }

    async fn lend(self: &Arc<Self>, wait: Duration) -> Result<Lease, EngineError> {
        let began = Instant::now();
        let place = self.place(wait).await?;
        let left = wait.saturating_sub(began.elapsed());
        retried(left, || self.lent_on(Arc::clone(&place))).await
    }

    /// One attempt at a lease on `place`: an idle connection that just answered, or one a task asks
    /// or dials. That task goes on where its caller leaves, and what it opens then goes back to the
    /// pool for the next caller; a second later it stops, and frees the place a server that hangs
    /// would keep. Nothing of the caller's unit crosses, its span included, which would stay open
    /// for as long.
    async fn lent_on(self: &Arc<Self>, place: Place) -> Result<Lease, EngineError> {
        let used = self.idle().pop_if(|last| last.unused_for() < ASK);
        if let Some(connection) = used {
            return Ok(Lease::new(Arc::clone(self), connection, true, place));
        }
        let (mut tell, told) = oneshot::channel();
        let pool = Arc::clone(self);
        tokio::spawn(async move {
            let abandoned = async {
                tell.closed().await;
                tokio::time::sleep(ASK).await;
            };
            let opened = tokio::select! {
                biased;
                opened = pool.until_closed(pool.connection()) => opened,
                () = abandoned => return,
            };
            let lent = opened.map(|(connection, untried)| {
                // Its drop gives the connection back where nobody takes it.
                Lease::new(Arc::clone(&pool), connection, untried, place)
            });
            // A caller that waited its whole time was told so, and one at a close of the close.
            if let Err(Err(met)) = tell.send(lent)
                && !matches!(met.class(), ErrorClass::Closed | ErrorClass::Unanswered)
            {
                tracing::warn!(
                    target: DATABASE,
                    endpoint = pool.dialer.address().endpoint(),
                    error = %error_message(&met),
                    "database connection not opened, its caller gone",
                );
            }
        });
        // Never told where its runtime ends.
        told.await
            .unwrap_or_else(|_ended| Err(EngineError::closed()))
    }

    async fn place(&self, wait: Duration) -> Result<Place, EngineError> {
        let place = within(wait, Arc::clone(&self.places).acquire_owned()).await;
        place
            .ok()
            .and_then(Result::ok)
            .map(Arc::new)
            .ok_or_else(|| {
                EngineError::met(
                    ErrorClass::Exhausted,
                    "no connection came free within the connect timeout",
                )
            })
    }

    /// An idle connection, `true` beside it, or one dialled where none answers: another
    /// caller's may come back between two dials.
    async fn connection(&self) -> Result<(Connection, bool), EngineError> {
        let idle = self.idle().pop();
        if let Some(mut connection) = idle
            && (connection.unused_for() < ASK || connection.ask(ASK).await.is_ok())
        {
            return Ok((connection, true));
        }
        // Never another idle one: what took this one may have taken each, and asking a
        // silent one costs its whole wait.
        Ok((self.dialer.dial_once().await?, false))
    }

    /// Take back what a lease held. One leaves for it where its time has come, its
    /// place kept until its goodbye is said.
    pub(crate) fn give_back(&self, connection: Connection, place: Place) {
        let mut idle = self.idle();
        let leaving = if self.closing.is_cancelled() || connection.age() >= LIFETIME {
            Some(connection)
        } else {
            idle.push(connection);
            let unused = idle.first().is_some_and(|first| first.unused_for() >= IDLE);
            unused.then(|| idle.remove(0))
        };
        drop(idle);
        if let (Some(leaving), Ok(runtime)) = (leaving, Handle::try_current()) {
            runtime.spawn(async move {
                leaving.goodbye().await;
                drop(place);
            });
        }
    }

    fn lent(&self) -> u32 {
        let free = u32::try_from(self.places.available_permits()).unwrap_or(u32::MAX);
        self.dialer.config.max_connections.saturating_sub(free)
    }

    /// Never held across an await.
    fn idle(&self) -> MutexGuard<'_, Vec<Connection>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ConnectionPool for Shared {
    fn name(&self) -> &str {
        &self.name
    }

    fn connections(&self) -> Option<PoolConnections> {
        let idle = u64::try_from(self.idle().len()).unwrap_or(u64::MAX);
        let max = u64::from(self.dialer.config.max_connections);
        let connections = PoolConnections::new(idle, u64::from(self.lent()), max, 0)
            .with_pending(self.waiting.load(Ordering::Relaxed));
        (!self.closing.is_cancelled()).then_some(connections)
    }

    fn timeouts(&self) -> u64 {
        self.timeouts.load(Ordering::Relaxed)
    }
}

impl DatabasePool {
    /// The pool `config` describes. It opens no connection, and refuses at once what
    /// no server would take.
    pub fn new(config: &DatabaseConfig) -> Result<Self, ConfigError> {
        let dialer = Dialer::new(config)?;
        let address = dialer.address();
        let most = usize::try_from(config.max_connections).unwrap_or(Semaphore::MAX_PERMITS);
        let shared = Arc::new(Shared {
            dialer,
            name: format!("{}/{}", address.endpoint(), address.database),
            places: Arc::new(Semaphore::new(most)),
            idle: Mutex::default(),
            closing: CancellationToken::new(),
            settles: TaskTracker::new(),
            waiting: AtomicU64::new(0),
            timeouts: AtomicU64::new(0),
        });
        connection_pool::observe(&shared);
        Ok(Self(shared))
    }

    /// Its database, after its endpoint: `localhost:5432/blog`.
    pub(crate) fn name(&self) -> &str {
        &self.0.name
    }

    /// Where the ends of its transactions run.
    pub(crate) fn settles(&self) -> &TaskTracker {
        &self.0.settles
    }

    /// How long [`lease`](Self::lease) holds its caller at most.
    pub(crate) fn lease_wait(&self) -> Duration {
        self.0.dialer.config.connect_timeout
    }

    /// How long a statement of its leases holds its caller at most.
    pub(crate) fn statement_wait(&self) -> Duration {
        self.0.dialer.config.statement_wait()
    }

    /// Prove that the database answers within the connect timeout and holds a
    /// statement to the pool's bound, or refuse in one sentence saying what to do.
    pub async fn prove(&self) -> anyhow::Result<()> {
        let connection = self.0.dialer.boot().await?;
        self.0.idle().push(connection);
        Ok(())
    }

    /// A connection of the pool's, held until the lease is dropped, or why none came
    /// within the connect timeout. Callers are served in their order.
    pub async fn lease(&self) -> Result<Lease, EngineError> {
        let pool = &self.0;
        let _waiting = Waiting::on(&pool.waiting);
        let lent = pool.until_closed(pool.lend(self.lease_wait())).await;
        // Only its wait running out ends one on what may clear.
        if lent.as_ref().is_err_and(|met| met.class().may_clear()) {
            pool.timeouts.fetch_add(1, Ordering::Relaxed);
        }
        lent
    }

    /// Whether the database answers, in one attempt: what refuses it is said at once, where a
    /// lease waits for it to clear. Its dial ends with it: a probe cut on a server that hangs holds
    /// no place against the next one.
    pub(crate) async fn check(&self) -> Result<(), EngineError> {
        let pool = &self.0;
        let answered = async {
            let place = pool.place(self.lease_wait()).await?;
            let (connection, _) = pool.connection().await?;
            pool.give_back(connection, place);
            Ok(())
        };
        pool.until_closed(answered).await
    }

    /// Wait for every transaction settling and the work held for its commit, then lend nothing
    /// more, wait for what is lent for the settle's time at most, and say goodbye on every
    /// connection. One still lent then is said at `warn`, and closes as its lease is dropped.
    pub async fn close(&self) {
        let pool = &self.0;
        pool.settles.close();
        pool.settles.wait().await;
        pool.closing.cancel();
        let idle = std::mem::take(&mut *pool.idle());
        let every = pool.places.acquire_many(pool.dialer.config.max_connections);
        tokio::join!(join_all(idle.into_iter().map(Connection::goodbye)), async {
            if within(SHUTDOWN_SETTLE_TIMEOUT, every).await.is_err() {
                tracing::warn!(
                    target: DATABASE,
                    checked_out = pool.lent(),
                    "pool closed with connections still checked out",
                );
            }
        },);
    }
}

impl fmt::Debug for DatabasePool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DatabasePool").field(&self.0.name).finish()
    }
}

/// One caller waiting, from its call until it is answered or gives up.
struct Waiting<'a>(&'a AtomicU64);

impl<'a> Waiting<'a> {
    fn on(waiting: &'a AtomicU64) -> Self {
        waiting.fetch_add(1, Ordering::Relaxed);
        Self(waiting)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}
