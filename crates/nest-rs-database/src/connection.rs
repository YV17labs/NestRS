//! [`Connection`] — the only way a session is spoken to.

use std::future::pending;
use std::mem;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt as _;
use futures_util::future::BoxFuture;
use nest_rs_core::{SHUTDOWN_SETTLE_TIMEOUT, Unanswered, contained_panic, within};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout};

use crate::engine::{Answer, Catalog, Ran, Session};
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::statement::{Kind, Statement};
use crate::target::DATABASE;

/// One connection to the database: open while its last exchange was answered,
/// closed by any other end.
pub(crate) struct Connection {
    session: Held,
    opened: Instant,
    answered: Instant,
}

/// Where a connection's session is.
enum Held {
    Here(Box<dyn Session>),
    /// Its caller gave up on a statement, which ends without it and gives the session back.
    Ending(Ending),
    Closed,
}

/// A statement its caller gave up on, until the server answered it.
struct Ending {
    statement: Arc<Statement>,
    started: Instant,
    ran: oneshot::Receiver<Result<Ran, EngineError>>,
}

/// A statement that failed once its caller gave up on it.
pub(crate) struct GivenUp {
    pub(crate) statement: Arc<Statement>,
    pub(crate) started: std::time::Instant,
    pub(crate) met: EngineError,
}

impl Connection {
    /// The connection `session` just opened.
    pub(crate) fn new(session: Box<dyn Session>) -> Self {
        let now = Instant::now();
        Self {
            session: Held::Here(session),
            opened: now,
            answered: now,
        }
    }

    /// How long ago it was opened.
    pub(crate) fn age(&self) -> Duration {
        self.opened.elapsed()
    }

    /// How long ago the server last answered it.
    pub(crate) fn unused_for(&self) -> Duration {
        self.answered.elapsed()
    }

    /// This connection while it is open and answers nothing, a closed one left in its place.
    pub(crate) fn take(&mut self) -> Option<Self> {
        let Held::Here(session) = mem::replace(&mut self.session, Held::Closed) else {
            return None;
        };
        Some(Self {
            session: Held::Here(session),
            ..*self
        })
    }

    /// Whether the server still answers it, asked for `wait` at most.
    pub(crate) async fn ask(&mut self, wait: Duration) -> Result<(), EngineError> {
        self.exchange(wait, |session| session.ask()).await
    }

    /// How long the server lets a statement of it run; `None` where nothing bounds one.
    pub(crate) async fn bound(&mut self, wait: Duration) -> Result<Option<Duration>, EngineError> {
        self.exchange(wait, |session| session.bound()).await
    }

    /// Run `statement`, for `wait` at most. Dropped before it answers, it ends all the same,
    /// within that wait and while this connection is held: [`given_up`](Self::given_up) says how,
    /// and is asked before the next one runs. One that opens or ends a transaction closes the
    /// connection instead.
    pub(crate) async fn run(
        &mut self,
        statement: &Arc<Statement>,
        wait: Duration,
    ) -> Result<Answer, EngineError> {
        let session = self.session()?;
        let started = Instant::now();
        let mut running = Running {
            ran: session.run(Arc::clone(statement)),
            statement,
            started,
            until: started + wait,
            session: &mut self.session,
            ended: false,
        };
        let ran = ended(running.until, &mut running.ran).await;
        running.ended = true;
        drop(running);
        let (session, answer) = ran?;
        self.kept(session, answer)
    }

    /// Wait, for `wait` at most, for the end of a statement its caller gave up on, and answer how
    /// it failed, where it did.
    pub(crate) async fn given_up(&mut self, wait: Duration) -> Option<GivenUp> {
        let Held::Ending(ending) = &mut self.session else {
            return None;
        };
        // Awaited where it stands: a caller giving up here loses nothing of it.
        let ran = match timeout(wait, &mut ending.ran).await {
            Ok(ran) => ran.unwrap_or_else(|_| Err(gone())),
            Err(_) => Err(EngineError::unanswered()),
        };
        let (statement, started) = (Arc::clone(&ending.statement), ending.started.into_std());
        self.session = Held::Closed;
        let answer = ran.and_then(|(session, answer)| self.kept(session, answer));
        let met = answer.err()?;
        Some(GivenUp {
            statement,
            started,
            met,
        })
    }

    /// What the database holds under the table of each of `entities`, read for `wait` at most.
    pub(crate) async fn catalog(
        &mut self,
        entities: &[&'static EntityInfo],
        wait: Duration,
    ) -> Result<Catalog, EngineError> {
        self.exchange(wait, |session| session.catalog(entities))
            .await
    }

    /// Say goodbye to the server and close, within the wait a shutdown leaves it.
    pub(crate) async fn goodbye(self) {
        let Held::Here(session) = self.session else {
            return;
        };
        if let Err(met) = answered(SHUTDOWN_SETTLE_TIMEOUT, session.goodbye()).await {
            tracing::warn!(
                target: DATABASE,
                error = %nest_rs_core::error_message(&met),
                "connection closed without a goodbye",
            );
        }
    }

    /// Its session, out of it.
    fn session(&mut self) -> Result<Box<dyn Session>, EngineError> {
        match mem::replace(&mut self.session, Held::Closed) {
            Held::Here(session) => Ok(session),
            _ => Err(gone()),
        }
    }

    /// `answer`, its `session` back in this connection where there is more to say on it.
    fn kept<T>(
        &mut self,
        session: Option<Box<dyn Session>>,
        answer: Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        if let Some(session) = session.filter(|_| !answer.as_ref().is_err_and(lost)) {
            self.session = Held::Here(session);
            self.answered = Instant::now();
        }
        answer
    }

    /// One exchange with the server. The session leaves the connection for its length
    /// and comes back only once the server answered, so an exchange that is cut, or
    /// dropped, closes it: its answer would otherwise be the next statement's.
    async fn exchange<T>(
        &mut self,
        wait: Duration,
        ask: impl for<'s> FnOnce(&'s mut dyn Session) -> BoxFuture<'s, Result<T, EngineError>>,
    ) -> Result<T, EngineError> {
        let mut session = self.session()?;
        let answer = answered(wait, ask(&mut *session)).await;
        self.kept(Some(session), answer)
    }
}

fn gone() -> EngineError {
    EngineError::met(
        ErrorClass::ConnectionLost,
        "the connection was lost with an earlier statement",
    )
}

/// Whether `met` leaves nothing of its connection to speak on.
fn lost(met: &EngineError) -> bool {
    matches!(
        met.class(),
        ErrorClass::ConnectionLost | ErrorClass::Unanswered
    )
}

/// A statement running on the session it took out of a connection.
struct Running<'a> {
    ran: BoxFuture<'static, Ran>,
    statement: &'a Arc<Statement>,
    started: Instant,
    until: Instant,
    session: &'a mut Held,
    ended: bool,
}

/// Its caller gave up on it: a transaction goes on past that, and its session is in the middle
/// of an answer. It is read to its end elsewhere, for as long as the connection is held.
impl Drop for Running<'_> {
    fn drop(&mut self) {
        // Whether its transaction is open is then known to nobody, and no other may run in it.
        let bounds = matches!(
            self.statement.kind,
            Kind::Begin | Kind::Commit | Kind::Rollback
        );
        let given_up = !self.ended && !bounds;
        let Some(runtime) = Handle::try_current().ok().filter(|_| given_up) else {
            return;
        };
        let (ran, until) = (mem::replace(&mut self.ran, pending().boxed()), self.until);
        let (mut back, ending) = oneshot::channel();
        *self.session = Held::Ending(Ending {
            statement: Arc::clone(self.statement),
            started: self.started,
            ran: ending,
        });
        runtime.spawn(async move {
            let ran = tokio::select! {
                biased;
                () = back.closed() => return,
                ran = ended(until, ran) => ran,
            };
            drop(back.send(ran));
        });
    }
}

/// What `ran` ends with by `until`.
async fn ended(until: Instant, ran: impl Future<Output = Ran>) -> Result<Ran, EngineError> {
    let left = until.saturating_duration_since(Instant::now());
    answered(left, ran.map(Ok)).await
}

/// What the driver's `call` answers within `wait`: a panic of its own is said once and
/// loses the connection, as the server closing it does.
pub(crate) async fn answered<T>(
    wait: Duration,
    call: impl Future<Output = Result<T, EngineError>>,
) -> Result<T, EngineError> {
    match within(wait, call).await {
        Ok(answer) => answer,
        Err(Unanswered::Panicked(payload)) => {
            contained_panic!(target: DATABASE, payload.as_ref(), "the database driver panicked");
            Err(EngineError::met(
                ErrorClass::ConnectionLost,
                "the database driver panicked",
            ))
        }
        Err(_) => Err(EngineError::unanswered()),
    }
}
