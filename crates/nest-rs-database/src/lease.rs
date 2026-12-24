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
use crate::engine::{Answer, Catalog};
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::{Entity, EntityInfo};
use crate::pool::Shared;
use crate::row_reader;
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

/// Where the lease's transaction stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Transaction {
    Closed,
    Open {
        writes: bool,
        /// Whether a statement of it was never sent, or was a write whose answer no field reads.
        missing: bool,
    },
    /// A refusal undid it, and the server takes nothing more of it but its end.
    Aborted,
}

impl Transaction {
    /// Why a `COMMIT` of it is a `ROLLBACK`: it would keep nothing, or what it wrote without
    /// the rest.
    fn undone(self) -> Option<&'static str> {
        match self {
            Self::Aborted => {
                Some("the transaction was aborted by an earlier refusal, and rolled back")
            }
            Self::Open {
                writes: true,
                missing: true,
            } => Some(
                "the transaction writes, and misses a statement refused before it was sent or a \
                 row no read would answer, so it was rolled back",
            ),
            _ => None,
        }
    }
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
        let counted = |answer: Answer| answer.values.map(|_| answer.rows);
        self.read(statement, counted).await
    }

    /// The rows of `E` that `statement` answers.
    pub(crate) async fn rows<E: Entity>(
        &mut self,
        statement: &Statement,
    ) -> Result<Vec<E>, EngineError> {
        self.read(statement, row_reader::rows).await
    }

    /// The one row of `E` that `statement` finds by a key, where there is one. Where the table
    /// lets several hold it, that is refused, and none is written.
    pub(crate) async fn one<E: Entity>(
        &mut self,
        statement: &Statement,
    ) -> Result<Option<E>, EngineError> {
        let read = |answer| {
            let mut rows = row_reader::rows(answer)?;
            if rows.len() > 1 {
                let name = E::info().name;
                let said = format!("several rows of `{name}` hold the key it is found by");
                return Err(EngineError::met(ErrorClass::Refused, said));
            }
            Ok(rows.pop())
        };
        self.read(statement, read).await
    }

    /// The one row of `E` that `statement` inserts.
    pub(crate) async fn row<E: Entity>(&mut self, statement: &Statement) -> Result<E, EngineError> {
        let none = || {
            let said = format!(
                "a trigger of its table kept the row of `{}` out",
                E::info().name
            );
            EngineError::met(ErrorClass::Refused, said)
        };
        let read = |answer| row_reader::rows(answer)?.pop().ok_or_else(none);
        self.read(statement, read).await
    }

    /// What `work` answers in the transaction open, or in one of its own, kept where it is `Ok`.
    pub(crate) async fn in_transaction<T>(
        &mut self,
        work: impl AsyncFnOnce(&mut Self) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        if self.transaction != Transaction::Closed {
            return work(self).await;
        }
        self.answer(&Statement::begin()).await?;
        match work(self).await {
            Ok(done) => self.answer(&Statement::commit()).await.map(|_| done),
            Err(met) => {
                drop(self.answer(&Statement::rollback()).await);
                Err(met)
            }
        }
    }

    /// What `read` makes of the answer to `statement`.
    ///
    /// Outside a transaction, a write of an entity's runs in one of its own, so that a row no
    /// field reads is not kept. So does any statement of one behind a pooler: sqlx prepares in
    /// one exchange and runs in the next, which the pooler may give another of its connections
    /// (`.claude/upstream/sqlx.md`).
    async fn read<T>(
        &mut self,
        statement: &Statement,
        read: impl FnOnce(Answer) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let writes = statement.kind == Kind::Write;
        let run = async |lease: &mut Self| {
            let answer = lease.answer(statement).await?;
            read(answer).map_err(|met| {
                if !writes {
                    return met;
                }
                if let Transaction::Open { missing, .. } = &mut lease.transaction {
                    *missing = true;
                }
                let said = format!("{met}, so the write is not kept");
                EngineError::met(met.class(), said)
            })
        };
        let alone = writes || self.pool.dialer.config.pooler.is_some();
        if alone && statement.bound.is_some() {
            return self.in_transaction(run).await;
        }
        run(self).await
    }

    /// What the database holds under the table of each of `entities`.
    pub(crate) async fn catalog(
        &mut self,
        entities: &[&'static EntityInfo],
    ) -> Result<Catalog, EngineError> {
        let wait = self.pool.dialer.config.statement_wait();
        self.connection.catalog(entities, wait).await
    }

    /// What the server answers `statement`, a `COMMIT` its transaction may not have being a
    /// `ROLLBACK`.
    async fn answer(&mut self, statement: &Statement) -> Result<Answer, EngineError> {
        let commit = statement.kind == Kind::Commit;
        let Some(why) = self.transaction.undone().filter(|_| commit) else {
            return self.said(statement).await;
        };
        self.said(&Statement::rollback()).await?;
        Err(EngineError::met(ErrorClass::TransactionAborted, why))
    }

    /// What the server answers `statement`, said in its one line and recorded once.
    async fn said(&mut self, statement: &Statement) -> Result<Answer, EngineError> {
        let started = Instant::now();
        let operation = operation(&self.pool.dialer, statement);
        let answer = self.sent(statement).await;
        let answer = answer.map_err(|met| statement.located(met));
        self.settle(statement.kind, answer.as_ref().err());
        let met = match &answer {
            Ok(answer) => answer.values.as_ref().err(),
            Err(met) => Some(met),
        };
        tracing::debug!(
            target: ORM,
            summary = %statement,
            rows = answer.as_ref().ok().map(|answer| answer.rows),
            error = met.map(|met| nest_rs_core::error_message(met)),
            duration_ms = duration_ms(started),
            text = statement.text(),
            "statement",
        );
        operation.ended_with(answer.as_ref().map(drop).map_err(failure));
        answer
    }

    async fn sent(&mut self, statement: &Statement) -> Result<Answer, EngineError> {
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

    /// Leave the transaction where a statement of `kind` does, refused with `met` or not.
    fn settle(&mut self, kind: Kind, met: Option<&EngineError>) {
        self.transaction = match (kind, met.map(EngineError::class), self.transaction) {
            (Kind::Begin, None, Transaction::Closed) => Transaction::Open {
                writes: false,
                missing: false,
            },
            // A `COMMIT` the server refuses ends its transaction all the same.
            (Kind::Commit, ..) | (Kind::Rollback, None, _) => Transaction::Closed,
            // Never sent, so the server's transaction stands.
            (
                _,
                Some(ErrorClass::Unwritable | ErrorClass::TooLarge),
                Transaction::Open { writes, .. },
            ) => Transaction::Open {
                writes: writes || kind == Kind::Write,
                missing: true,
            },
            (_, Some(_), Transaction::Open { .. }) => Transaction::Aborted,
            (Kind::Write, None, Transaction::Open { missing, .. }) => Transaction::Open {
                writes: true,
                missing,
            },
            (_, _, stands) => stands,
        };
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
