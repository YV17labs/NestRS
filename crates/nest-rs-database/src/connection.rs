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
use tokio::time::Instant;

use crate::engine::{Answer, Catalog, Ran, Session};
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::statement::Statement;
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
    Ending(oneshot::Receiver<Box<dyn Session>>),
    Closed,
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
    /// within that wait and while this connection is held, and the next one waits for it.
    pub(crate) async fn run(
        &mut self,
        statement: &Arc<Statement>,
        wait: Duration,
    ) -> Result<Answer, EngineError> {
        let until = Instant::now() + wait;
        let session = self.session(until).await?;
        let mut running = Running {
            ran: session.run(Arc::clone(statement)),
            until,
            session: &mut self.session,
            ended: false,
        };
        let ran = ended(until, &mut running.ran).await;
        running.ended = true;
        drop(running);
        let (session, answer) = ran?;
        if !answer.as_ref().is_err_and(lost) {
            self.session = Held::Here(session);
            self.answered = Instant::now();
        }
        answer
    }

    /// Wait for the end of a statement its caller gave up on: whether the connection is open.
    pub(crate) async fn settled(&mut self, wait: Duration) -> bool {
        let session = self.session(Instant::now() + wait).await;
        let open = session.is_ok();
        self.session = session.map_or(Held::Closed, Held::Here);
        open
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

    /// Its session, out of it, once the server answered what it was asked before.
    async fn session(&mut self, until: Instant) -> Result<Box<dyn Session>, EngineError> {
        if let Held::Ending(ending) = &mut self.session {
            // Awaited where it stands: a caller giving up here loses nothing of it.
            let ended = tokio::time::timeout_at(until, ending).await;
            self.session = match ended {
                Ok(Ok(session)) => Held::Here(session),
                Ok(Err(_)) => Held::Closed,
                Err(_) => {
                    self.session = Held::Closed;
                    return Err(EngineError::unanswered());
                }
            };
        }
        match mem::replace(&mut self.session, Held::Closed) {
            Held::Here(session) => Ok(session),
            _ => Err(EngineError::met(
                ErrorClass::ConnectionLost,
                "the connection was lost with an earlier statement",
            )),
        }
    }

    /// One exchange with the server. The session leaves the connection for its length
    /// and comes back only once the server answered, so an exchange that is cut, or
    /// dropped, closes it: its answer would otherwise be the next statement's.
    async fn exchange<T>(
        &mut self,
        wait: Duration,
        ask: impl for<'s> FnOnce(&'s mut dyn Session) -> BoxFuture<'s, Result<T, EngineError>>,
    ) -> Result<T, EngineError> {
        let until = Instant::now() + wait;
        let mut session = self.session(until).await?;
        let left = until.saturating_duration_since(Instant::now());
        let answer = answered(left, ask(&mut *session)).await;
        if !answer.as_ref().is_err_and(lost) {
            self.session = Held::Here(session);
            self.answered = Instant::now();
        }
        answer
    }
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
    until: Instant,
    session: &'a mut Held,
    ended: bool,
}

/// Its caller gave up on it: a transaction goes on past that, and its session is in the middle
/// of an answer. It is read to its end elsewhere, for as long as the connection is held.
impl Drop for Running<'_> {
    fn drop(&mut self) {
        let Some(runtime) = Handle::try_current().ok().filter(|_| !self.ended) else {
            return;
        };
        let (ran, until) = (mem::replace(&mut self.ran, pending().boxed()), self.until);
        let (mut back, ending) = oneshot::channel();
        *self.session = Held::Ending(ending);
        runtime.spawn(async move {
            let ran = tokio::select! {
                biased;
                () = back.closed() => return,
                ran = ended(until, ran) => ran,
            };
            if let Ok((session, answer)) = ran
                && !answer.as_ref().is_err_and(lost)
            {
                drop(back.send(session));
            }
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
