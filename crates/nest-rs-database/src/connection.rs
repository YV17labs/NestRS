//! [`Connection`] — the only way a session is spoken to.

use std::time::Duration;

use futures_util::future::BoxFuture;
use nest_rs_core::{SHUTDOWN_SETTLE_TIMEOUT, Unanswered, contained_panic, within};
use tokio::time::Instant;

use crate::engine::{Answer, Catalog, Session};
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::statement::Statement;
use crate::target::DATABASE;

/// One connection to the database: open while its last exchange was answered,
/// closed by any other end, an exchange dropped halfway among them.
pub(crate) struct Connection {
    session: Option<Box<dyn Session>>,
    opened: Instant,
    answered: Instant,
}

impl Connection {
    /// The connection `session` just opened.
    pub(crate) fn new(session: Box<dyn Session>) -> Self {
        let now = Instant::now();
        Self {
            session: Some(session),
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

    /// This connection while it is open, a closed one left in its place.
    pub(crate) fn take(&mut self) -> Option<Self> {
        Some(Self {
            session: Some(self.session.take()?),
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

    /// Run `statement`, for `wait` at most.
    pub(crate) async fn run(
        &mut self,
        statement: &Statement,
        wait: Duration,
    ) -> Result<Answer, EngineError> {
        self.exchange(wait, |session| session.run(statement)).await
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
    pub(crate) async fn goodbye(mut self) {
        let Some(session) = self.session.take() else {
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

    /// One exchange with the server. The session leaves the connection for its length
    /// and comes back only once the server answered, so an exchange that is cut, or
    /// dropped, closes it: its answer would otherwise be the next statement's.
    async fn exchange<T>(
        &mut self,
        wait: Duration,
        ask: impl for<'s> FnOnce(&'s mut dyn Session) -> BoxFuture<'s, Result<T, EngineError>>,
    ) -> Result<T, EngineError> {
        let Some(mut session) = self.session.take() else {
            return Err(EngineError::met(
                ErrorClass::ConnectionLost,
                "the connection was lost with an earlier statement",
            ));
        };
        let answer = answered(wait, ask(&mut *session)).await;
        let lost = |met: &EngineError| {
            matches!(
                met.class(),
                ErrorClass::ConnectionLost | ErrorClass::Unanswered
            )
        };
        if !answer.as_ref().is_err_and(lost) {
            self.session = Some(session);
            self.answered = Instant::now();
        }
        answer
    }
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
