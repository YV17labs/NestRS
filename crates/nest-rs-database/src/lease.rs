//! [`Lease`] — one connection of the pool, held by one caller.

use std::sync::Arc;
use std::time::Instant;

use nest_rs_core::client_operation::{
    ClientValue, DB_CLIENT_OPERATION_DURATION, DB_COLLECTION_NAME, DB_NAMESPACE, DB_OPERATION_NAME,
    DB_QUERY_SUMMARY, DB_SYSTEM_NAME, DatabaseFailure, PendingClientOperation, SERVER_ADDRESS,
    SERVER_PORT, is_recorded_here,
};
use nest_rs_core::operation_log::duration_ms;
use tokio::sync::OwnedSemaphorePermit;

use crate::connection::Connection;
use crate::dialer::{Dialer, retried};
use crate::engine_error::{EngineError, ErrorClass};
use crate::pool::Shared;
use crate::statement::{Kind, Statement};
use crate::target::ORM;

/// One connection of the pool, lent until it is dropped.
pub struct Lease {
    pool: Arc<Shared>,
    connection: Connection,
    transaction: Transaction,
    /// Whether its connection came idle and nothing ran on it yet: it may have been
    /// lost since it last answered, without the pool knowing.
    untried: bool,
    place: Option<OwnedSemaphorePermit>,
}

/// Where the lease's transaction stands, as the server holds it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Transaction {
    Closed,
    Open,
    /// A refusal undid it, and the server takes nothing more of it but its end.
    Aborted,
}

impl Lease {
    pub(crate) fn new(
        pool: Arc<Shared>,
        connection: Connection,
        untried: bool,
        place: OwnedSemaphorePermit,
    ) -> Self {
        Self {
            pool,
            connection,
            transaction: Transaction::Closed,
            untried,
            place: Some(place),
        }
    }

    /// Run `statement`, for its statement timeout and a second at most, and answer how
    /// many rows it read or wrote.
    ///
    /// The first statement of a lease is sent once more where the connection it was
    /// lent turns out dead, if it is a read or a `BEGIN`: nothing it did can be done
    /// twice. The pool sends no other twice.
    ///
    /// Dropped before it answers, it closes the connection it ran on: what the server
    /// was doing goes on there until its own bound.
    pub async fn run(&mut self, statement: &Statement) -> Result<u64, EngineError> {
        let started = Instant::now();
        let operation = operation(&self.pool.dialer, statement);
        let answer = self.sent(*statement).await;
        let answer = self.settled(statement.kind, answer);
        tracing::debug!(
            target: ORM,
            summary = %statement,
            rows = answer.as_ref().ok(),
            error = answer.as_ref().err().map(|met| nest_rs_core::error_message(met)),
            duration_ms = duration_ms(started),
            text = statement.text,
            "statement",
        );
        operation.ended_with(answer.as_ref().map(drop).map_err(failure));
        answer
    }

    async fn sent(&mut self, statement: Statement) -> Result<u64, EngineError> {
        let config = &self.pool.dialer.config;
        let (wait, began) = (config.statement_wait(), tokio::time::Instant::now());
        let left = || wait.saturating_sub(began.elapsed());
        let again =
            std::mem::take(&mut self.untried) && matches!(statement.kind, Kind::Read | Kind::Begin);
        match self.connection.run(statement, wait).await {
            Err(met) if again && met.class() == ErrorClass::ConnectionLost => {
                let wait = left().min(config.connect_timeout);
                let dialled = retried(wait, || self.pool.dialer.dial_once());
                self.connection = self.pool.until_closed(dialled).await?;
                self.connection.run(statement, left()).await
            }
            answer => answer,
        }
    }

    /// `answer`, once the transaction stands where it leaves it.
    fn settled(
        &mut self,
        kind: Kind,
        answer: Result<u64, EngineError>,
    ) -> Result<u64, EngineError> {
        let was = self.transaction;
        self.transaction = match (kind, &answer) {
            (Kind::Begin, Ok(_)) => Transaction::Open,
            // A `COMMIT` the server refuses ends its transaction all the same.
            (Kind::Commit, _) | (Kind::Rollback, Ok(_)) => Transaction::Closed,
            (_, Err(_)) if was == Transaction::Open => Transaction::Aborted,
            _ => was,
        };
        if kind == Kind::Commit && was == Transaction::Aborted && answer.is_ok() {
            // The server answers that `COMMIT` with a `ROLLBACK` tag and no error, and
            // sqlx drops the tag.
            return Err(EngineError::met(
                ErrorClass::TransactionAborted,
                "the transaction was aborted by an earlier refusal, and rolled back",
            ));
        }
        answer
    }
}

/// Give the connection back where the next caller may run anything on it, and close it
/// where its transaction is open, which no other may inherit.
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take()
            && self.transaction == Transaction::Closed
            && let Some(place) = self.place.take()
        {
            self.pool.give_back(connection, place);
        }
    }
}

/// The client operation `statement` is recorded as, described only where something
/// records it.
fn operation(dialer: &Dialer, statement: &Statement) -> PendingClientOperation {
    if !is_recorded_here() {
        return PendingClientOperation::untimed();
    }
    let address = dialer.address();
    let summary = statement.to_string();
    let collection = statement
        .collection
        .map(|name| (DB_COLLECTION_NAME, ClientValue::Text(name)));
    let port = (!address.is_socket())
        .then(|| (SERVER_PORT, ClientValue::Integer(i64::from(address.port))));
    let attributes: Vec<_> = [
        (DB_SYSTEM_NAME, ClientValue::Text(address.engine.system())),
        (DB_NAMESPACE, ClientValue::Text(&address.database)),
        (DB_OPERATION_NAME, ClientValue::Text(statement.operation)),
        (DB_QUERY_SUMMARY, ClientValue::Text(&summary)),
        (SERVER_ADDRESS, ClientValue::Text(&address.host)),
    ]
    .into_iter()
    .chain(collection)
    .chain(port)
    .collect();
    PendingClientOperation::start(&DB_CLIENT_OPERATION_DURATION, summary.clone(), &attributes)
}

/// How the conventions record what `met` was.
fn failure(met: &EngineError) -> DatabaseFailure<'_> {
    match (met.code(), met.class()) {
        (Some(code), _) => DatabaseFailure::Refused(code),
        (None, ErrorClass::Unanswered) => DatabaseFailure::TimedOut,
        (None, _) => DatabaseFailure::Unanswered,
    }
}
