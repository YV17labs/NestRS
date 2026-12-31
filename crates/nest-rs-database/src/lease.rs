//! [`Lease`] — one connection of the pool, held by one caller.

use std::collections::HashSet;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use nest_rs_core::client_operation::{
    ClientValue, DB_CLIENT_OPERATION_DURATION, DB_COLLECTION_NAME, DB_NAMESPACE, DB_OPERATION_NAME,
    DB_QUERY_SUMMARY, DB_SYSTEM_NAME, DatabaseFailure, PendingClientOperation, SERVER_ADDRESS,
    SERVER_PORT, is_recorded_here,
};
use nest_rs_core::error_message;
use nest_rs_core::operation_log::duration_ms;
use tokio::sync::OwnedSemaphorePermit;

use crate::connection::{Connection, GivenUp};
use crate::dialer::{Dialer, retried};
use crate::engine::{Answer, Catalog};
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::key::Key;
use crate::loadable::Loadable;
use crate::loaded_rows::{Follow, Following, LoadedRows};
use crate::loading::Loading;
use crate::pool::Shared;
use crate::row_filter::RowFilter;
use crate::row_reader::RowReader;
use crate::statement::{Kind, Statement, incomputable};
use crate::target::ORM;
use crate::value::Value;

/// One connection of the pool, lent until it is dropped.
pub struct Lease {
    pool: Arc<Shared>,
    connection: Connection,
    transaction: Transaction,
    /// What stands around the level open last, the transaction itself first.
    around: Vec<Transaction>,
    /// Whether a statement that may write was sent since the last `BEGIN`: else a `COMMIT` nothing
    /// answers leaves nothing to doubt.
    wrote: bool,
    /// What it met of another transaction, where it was told of nothing since.
    conflict: Option<EngineError>,
    /// Whether its connection came idle and nothing ran on it yet: it may have been
    /// lost since it last answered, without the pool knowing.
    untried: bool,
    place: Option<OwnedSemaphorePermit>,
}

/// Where the lease's transaction stands, or the level of it open last.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Transaction {
    Closed,
    Open {
        writes: bool,
        /// Whether a statement of it was never sent, or was one that may write whose answer no
        /// field reads or its caller gave up on.
        missing: bool,
        /// How many rows it inserted, changed or erased, those of a level undone left out.
        rows: u64,
    },
    /// Something undid it, and it can only roll back.
    Aborted {
        /// Whether the same thing asked again may be answered.
        clears: bool,
    },
    /// A `COMMIT` of it was sent, and nothing says whether it was made.
    InDoubt {
        /// Whether its line was filed.
        said: bool,
    },
}

/// What the line of a lone write's commit names in place of an edge.
const WRITE: &str = "write";

impl Transaction {
    /// Nothing sent yet.
    const OPENED: Self = Self::Open {
        writes: false,
        missing: false,
        rows: 0,
    };

    /// Why a `COMMIT` of it is a `ROLLBACK`: it would keep nothing, or what it wrote without
    /// the rest.
    fn undone(self) -> Option<&'static str> {
        match self {
            Self::Aborted { .. } => {
                Some("the transaction was aborted by an earlier refusal, and rolled back")
            }
            Self::Open {
                writes: true,
                missing: true,
                ..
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
            around: Vec::new(),
            wrote: false,
            conflict: None,
            untried,
            place: Some(place),
        }
    }

    /// Run `statement`, for its statement timeout and a second at most, and answer how
    /// many rows it read or wrote.
    ///
    /// The first statement of a lease is sent once more where the connection it was
    /// lent turns out dead, if it is a `BEGIN` or a read that calls nothing that may write:
    /// nothing it did can be done twice. The pool sends no other twice.
    ///
    /// Dropped before it answers, it is read to its end while this lease is held, and the next
    /// statement waits for that. One that opens or ends a transaction closes its connection
    /// instead, and the lease runs nothing more.
    pub async fn run(&mut self, statement: &Statement) -> Result<u64, EngineError> {
        let counted = |answer: Answer, _| answer.values.map(|_| answer.rows);
        self.read(&Arc::new(statement.clone()), counted).await
    }

    /// What `read` makes of each row `statement` answers.
    pub async fn answered<T>(
        &mut self,
        statement: Statement,
        read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
    ) -> Result<Vec<T>, EngineError> {
        self.checked(statement, read, Ok).await
    }

    /// What `read` makes of the one row of `entity` that `statement` finds by a key, where there
    /// is one. Where the table lets several hold it, that is refused, and none is written.
    pub async fn one<T>(
        &mut self,
        statement: Statement,
        entity: &'static EntityInfo,
        read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
    ) -> Result<Option<T>, EngineError> {
        let one = |mut rows: Vec<T>| match rows.len() {
            0 | 1 => Ok(rows.pop()),
            _ => Err(entity.several()),
        };
        self.checked(statement, read, one).await
    }

    /// What `read` makes of the one row that `statement` answers, whatever the database holds: a
    /// text that adds nothing up answers another number of them, and none is picked.
    pub async fn computed<T>(
        &mut self,
        statement: Statement,
        read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let one = |rows: Vec<T>| match <[T; 1]>::try_from(rows) {
            Ok([row]) => Ok(row),
            Err(rows) if rows.is_empty() => Err(incomputable("nothing")),
            Err(_) => Err(incomputable("several rows")),
        };
        self.checked(statement, read, one).await
    }

    /// How many rows `statement` writes, and how many of them are not kept, where it asks.
    pub async fn wrote(&mut self, statement: Statement) -> Result<(u64, u64), EngineError> {
        if statement.width() == 0 {
            return Ok((self.run(&statement).await?, 0));
        }
        let read = |row: &mut RowReader<'_>| {
            let (wrote, refused) = (row.read::<i64>()?, row.read::<i64>()?);
            Ok((wrote.unsigned_abs(), refused.unsigned_abs()))
        };
        let tally = self.answered(statement, read).await?.pop();
        Ok(tally.unwrap_or_default())
    }

    /// What `check` makes of the rows `statement` answers, each as `read` reads it.
    async fn checked<T, A>(
        &mut self,
        statement: Statement,
        read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
        check: impl FnOnce(Vec<T>) -> Result<A, EngineError>,
    ) -> Result<A, EngineError> {
        let statement = Arc::new(statement);
        let rows = |answer: Answer, apart| {
            let rows = LoadedRows::new(Arc::clone(&statement), answer.values?, apart);
            check(rows.all(read)?)
        };
        self.read(&statement, rows).await
    }

    /// What `work` writes and answers in the transaction open, or in one of its own, kept where it
    /// is `Ok`.
    pub async fn in_transaction<T, E: From<EngineError>>(
        &mut self,
        work: impl AsyncFnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        if self.transaction != Transaction::Closed {
            return work(self).await;
        }
        self.open().await?;
        match work(self).await {
            Ok(done) => match self.end(true).await {
                Ok(()) => Ok(done),
                Err(met) if self.in_doubt() => {
                    unanswered(WRITE, &met);
                    self.transaction = Transaction::InDoubt { said: true };
                    Err(met.in_doubt().into())
                }
                Err(met) => Err(met.into()),
            },
            Err(met) => {
                drop(self.end(false).await);
                Err(met)
            }
        }
    }

    /// Open a transaction, or a level of the one open, which rolls back alone.
    pub(crate) async fn open(&mut self) -> Result<(), EngineError> {
        let statement = match self.transaction {
            Transaction::Closed => Statement::begin(),
            _ => Statement::savepoint(self.around.len() + 1),
        };
        self.answer(&Arc::new(statement)).await.map(drop)
    }

    /// End the level open last, or the transaction where none is, what it wrote kept or not.
    pub(crate) async fn end(&mut self, keep: bool) -> Result<(), EngineError> {
        let statement = match (self.around.len(), keep) {
            (0, true) => Statement::commit(),
            (0, false) => Statement::rollback(),
            (depth, true) => Statement::release(depth),
            (depth, false) => Statement::undo(depth),
        };
        self.answer(&Arc::new(statement)).await.map(drop)
    }

    /// Leave the level open last as it stands on the server: what is around it can only roll
    /// back, which undoes it too; `clears` as [`condemn`](Self::condemn) says.
    pub(crate) fn leave(&mut self, clears: bool) {
        if let Some(around) = self.around.pop() {
            self.transaction = around;
            self.condemn(clears);
        }
    }

    /// That a write met another transaction, `said` saying how: this one can only roll back, and
    /// the same asked again may be answered.
    pub fn lost(&mut self, said: &'static str) -> EngineError {
        self.condemn(true);
        let met = EngineError::met(ErrorClass::Conflict, said);
        self.conflict = Some(met.clone());
        met
    }

    /// What it met of another transaction, where it was told of nothing since.
    pub(crate) fn conflict(&self) -> Option<EngineError> {
        self.conflict.clone()
    }

    /// Leave the transaction, or the level open last, able only to roll back; `clears` says
    /// whether the same thing asked again may be answered. What condemned it first stands.
    pub(crate) fn condemn(&mut self, clears: bool) {
        if matches!(self.transaction, Transaction::Open { .. }) {
            self.transaction = Transaction::Aborted { clears };
        }
    }

    /// How many rows its transaction inserted, changed or erased, or the level open last: none
    /// where it can only roll back.
    pub(crate) fn rows(&self) -> u64 {
        match self.transaction {
            Transaction::Open { rows, .. } => rows,
            _ => 0,
        }
    }

    /// Whether its commit would leave something to run again, what it may have written or the work
    /// `held` for it: nothing, where it can only roll back.
    pub(crate) fn leaves(&self, held: bool) -> bool {
        (self.wrote || held) && self.transaction.undone().is_none()
    }

    /// Whether its `COMMIT` was sent over what it may have written, and nothing says that it was
    /// made.
    pub(crate) fn in_doubt(&self) -> bool {
        self.doubt().is_some()
    }

    /// Whether a line said that [`in_doubt`](Self::in_doubt) is so; `None` where it is not.
    pub(crate) fn doubt(&self) -> Option<bool> {
        match self.transaction {
            Transaction::InDoubt { said } => Some(said),
            _ => None,
        }
    }

    /// Whether a `COMMIT` that `met` this may have been made: a server that refuses one says so
    /// under a code, which a pooler gives for the server it lost too.
    fn may_be_made(&self, met: &EngineError) -> bool {
        let lost = matches!(
            met.class(),
            ErrorClass::ConnectionLost | ErrorClass::Unanswered
        );
        self.wrote && lost && (met.code().is_none() || self.pool.dialer.config.pooler.is_some())
    }

    /// Whether what it holds can no longer be kept, and then whether the same thing asked again
    /// may be answered. A statement its caller gave up on ends first.
    pub(crate) async fn undone(&mut self) -> Option<bool> {
        self.catch_up().await;
        match self.transaction {
            Transaction::Aborted { clears } => Some(clears),
            stands => stands.undone().map(|_| false),
        }
    }

    /// What `read` makes of the answer to `statement`, and of what it reads apart for its rows.
    ///
    /// Outside a transaction, one of an entity's that may write runs in one of its own, so that
    /// nothing it wrote is kept where no field reads a row, or where its answer is lost. So does
    /// any statement of an entity's behind a pooler: sqlx prepares in one exchange and runs in the
    /// next, which the pooler may give another of its connections (`.claude/upstream/sqlx.md`).
    async fn read<T>(
        &mut self,
        statement: &Arc<Statement>,
        read: impl FnOnce(Answer, Vec<Following>) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let run = async |lease: &mut Self| {
            let mut answer = lease.answer(statement).await?;
            let read = async {
                lease.ask_again(statement, &mut answer).await?;
                let apart = lease.followed(statement, &answer).await?;
                read(answer, apart)
            };
            read.await.map_err(|met| lease.unread(statement, met))
        };
        self.whole(statement, run).await
    }

    /// The rows of `loading`, each with what is read for it.
    pub async fn load<N, L: Loadable<N>>(
        &mut self,
        loading: Loading<L, N>,
    ) -> Result<L::Loaded, EngineError> {
        let (follow, loaded) = loading.parted();
        let statement = Arc::clone(follow.statement());
        let run = async |lease: &mut Self| {
            let loaded = lease.following(follow).await.and_then(loaded);
            loaded.map_err(|met| lease.unread(&statement, met))
        };
        self.whole(&statement, run).await
    }

    /// What `run` answers, which sends `statement` and what goes with it, in a transaction of its
    /// own where [`read`](Self::read) says that it needs one.
    async fn whole<T>(
        &mut self,
        statement: &Statement,
        run: impl AsyncFnOnce(&mut Self) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let alone = statement.may_write() || self.pool.dialer.config.pooler.is_some();
        if alone && statement.bound.is_some() {
            return self.in_transaction(run).await;
        }
        run(self).await
    }

    /// `met` by what no field reads of the answer to `statement`: nothing that one may have written
    /// is kept.
    fn unread(&mut self, statement: &Statement, met: EngineError) -> EngineError {
        // A refusal undid it already.
        let Transaction::Open { missing, .. } = &mut self.transaction else {
            return met;
        };
        if !statement.may_write() {
            return met;
        }
        *missing = true;
        let said = format!("{met}, so nothing it wrote is kept");
        EngineError::met(met.class(), said)
    }

    /// Ask of the rows of its `answer` that changed since `statement` began whether their reader may read
    /// them as they stand, which it holds until the transaction ends.
    async fn ask_again(
        &mut self,
        statement: &Statement,
        answer: &mut Answer,
    ) -> Result<(), EngineError> {
        let read_for = statement.bound.as_ref().and_then(|bound| {
            let read = bound.read_for.as_ref().filter(|read| read.asked)?;
            Some((bound.entity, read.reaches))
        });
        let (Some((entity, reaches)), Ok(values)) = (read_for, &mut answer.values) else {
            return Ok(());
        };
        let said = entity.columns.len();
        let changed = |row: &&mut [Value]| matches!(row[said], Value::Null(_));
        let rows = values.chunks_mut(statement.width()).filter(changed);
        let mut rows: Vec<&mut [Value]> = rows.collect();
        if rows.is_empty() {
            return Ok(());
        }
        let key = |row: &&mut [Value]| entity.key.iter().map(|place| row[*place].clone()).collect();
        let keys: Vec<Vec<Value>> = rows.iter().map(key).collect();
        let filter = RowFilter::reached(entity, reaches).with_deleted();
        let again = Statement::keys_reached(entity, &filter, &keys);
        let readable = self.answer(&Arc::new(again)).await?.values?;
        let readable: HashSet<Key<'_>> = readable.chunks(entity.key.len()).map(Key).collect();
        for (row, key) in rows.iter_mut().zip(&keys) {
            row[said] = Value::Bool(readable.contains(&Key(key)));
        }
        Ok(())
    }

    /// What `statement` reads apart for the rows of its `answer`.
    async fn followed(
        &mut self,
        statement: &Statement,
        answer: &Answer,
    ) -> Result<Vec<Following>, EngineError> {
        let mut apart = Vec::new();
        if let (Some(bound), Ok(values)) = (&statement.bound, &answer.values) {
            for read in &bound.apart {
                let held = values.iter().skip(read.near).step_by(statement.width());
                let target = (read.related.target)();
                let filter = RowFilter::reached(target, read.reaches);
                let follow = Follow::new(read.related.clone(), filter, held);
                apart.push(self.following(follow).await?);
            }
        }
        Ok(apart)
    }

    /// What `follow` asks for, and what is read apart for it.
    fn following(
        &mut self,
        follow: Follow,
    ) -> Pin<Box<dyn Future<Output = Result<Following, EngineError>> + Send + '_>> {
        Box::pin(async move {
            let Some(statement) = follow.sent() else {
                return follow.answered(Vec::new(), Vec::new());
            };
            let answer = self.answer(statement).await?;
            let apart = self.followed(statement, &answer).await?;
            follow.answered(answer.values?, apart)
        })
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
    async fn answer(&mut self, statement: &Arc<Statement>) -> Result<Answer, EngineError> {
        self.catch_up().await;
        let commit = statement.kind == Kind::Commit;
        let Some(why) = self.transaction.undone().filter(|_| commit) else {
            return self.said(statement).await;
        };
        self.said(&Arc::new(Statement::rollback())).await?;
        Err(EngineError::met(ErrorClass::TransactionAborted, why))
    }

    /// Hear how a statement its caller gave up on ended: refused, it undid the transaction as any
    /// other does.
    pub(crate) async fn catch_up(&mut self) {
        let wait = self.pool.dialer.config.statement_wait();
        let given_up = self.connection.given_up(wait).await;
        if let Some(GivenUp {
            statement,
            started,
            met,
        }) = given_up
        {
            drop(self.heard(&statement, started, Err(met)));
        }
    }

    /// What the server answers `statement`, said in its one line and recorded once.
    async fn said(&mut self, statement: &Arc<Statement>) -> Result<Answer, EngineError> {
        let started = Instant::now();
        let operation = operation(&self.pool.dialer, statement);
        let stood = self.transaction;
        self.wrote = statement.may_write() || self.wrote && statement.kind != Kind::Begin;
        // Until it answers: a caller giving up on it does not know what it did.
        match (statement.kind, stood) {
            (_, Transaction::Open { rows, .. }) if statement.may_write() => {
                self.transaction = Transaction::Open {
                    writes: true,
                    missing: true,
                    rows,
                };
            }
            (Kind::Commit, _) if self.wrote => {
                self.transaction = Transaction::InDoubt { said: false };
            }
            _ => {}
        }
        let answer = self.sent(statement).await;
        self.transaction = stood;
        let answer = self.heard(statement, started, answer);
        operation.ended_with(answer.as_ref().map(drop).map_err(failure));
        answer
    }

    /// What the server answered `statement`, sent as it `started`: the transaction left where that
    /// leaves it, and its line said.
    fn heard(
        &mut self,
        statement: &Statement,
        started: Instant,
        answer: Result<Answer, EngineError>,
    ) -> Result<Answer, EngineError> {
        let answer = answer.map_err(|met| statement.located(met));
        self.settle(
            statement,
            answer.as_ref().map(|answer| statement.wrote(answer)),
        );
        let met = match &answer {
            Ok(answer) => answer.values.as_ref().err(),
            Err(met) => Some(met),
        };
        tracing::debug!(
            target: ORM,
            summary = %statement,
            rows = answer.as_ref().ok().map(|answer| answer.rows),
            error = met.map(|met| error_message(met)),
            duration_ms = duration_ms(started),
            text = statement.text(),
            "statement",
        );
        answer
    }

    async fn sent(&mut self, statement: &Arc<Statement>) -> Result<Answer, EngineError> {
        let config = &self.pool.dialer.config;
        let (wait, began) = (config.statement_wait(), tokio::time::Instant::now());
        let left = || wait.saturating_sub(began.elapsed());
        let repeatable =
            matches!(statement.kind, Kind::Read | Kind::Begin) && !statement.may_write();
        let again = std::mem::take(&mut self.untried) && repeatable;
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

    /// Leave the transaction where `statement` does, which `wrote` so many rows or was refused.
    fn settle(&mut self, statement: &Statement, wrote: Result<u64, &EngineError>) {
        let met = wrote.err();
        let undoes = statement.kind == Kind::Undo;
        match met {
            Some(met) if met.class() == ErrorClass::Conflict => self.conflict = Some(met.clone()),
            // Undone or to be, the block that met it says so yet to what is around it.
            _ if undoes || matches!(self.transaction, Transaction::Aborted { .. }) => {}
            _ => self.conflict = None,
        }
        self.transaction = match (
            statement.kind,
            met.map(EngineError::class),
            self.transaction,
        ) {
            (Kind::Begin, None, Transaction::Closed) => Transaction::OPENED,
            (Kind::Commit, Some(_), _) if met.is_some_and(|met| self.may_be_made(met)) => {
                Transaction::InDoubt { said: false }
            }
            // A `COMMIT` the server refuses ends its transaction all the same, or its connection.
            (Kind::Commit, ..) | (Kind::Rollback, None, _) => {
                self.around.clear();
                Transaction::Closed
            }
            (Kind::Savepoint, None, stands) => {
                self.around.push(stands);
                Transaction::OPENED
            }
            (Kind::Release, None, level) => match (self.around.pop(), level) {
                (
                    Some(Transaction::Open {
                        writes,
                        missing,
                        rows,
                    }),
                    Transaction::Open {
                        writes: wrote,
                        missing: missed,
                        rows: more,
                    },
                ) => Transaction::Open {
                    writes: writes || wrote,
                    missing: missing || missed,
                    rows: rows + more,
                },
                (around, _) => around.unwrap_or(Transaction::Closed),
            },
            (Kind::Undo, None, _) => self.around.pop().unwrap_or(Transaction::Closed),
            // Never sent, so the server's transaction stands: a read called nothing, whatever its
            // SQL holds, and a write is missing from it.
            (
                _,
                Some(ErrorClass::Unwritable | ErrorClass::TooLarge),
                Transaction::Open { writes, rows, .. },
            ) => Transaction::Open {
                writes: writes || statement.kind == Kind::Write,
                missing: true,
                rows,
            },
            (_, Some(class), Transaction::Open { .. }) => Transaction::Aborted {
                clears: class.may_clear(),
            },
            (_, None, Transaction::Open { missing, rows, .. }) if statement.may_write() => {
                Transaction::Open {
                    writes: true,
                    missing,
                    rows: rows + wrote.unwrap_or_default(),
                }
            }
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

/// The line of a `COMMIT` nothing answered, `transport` naming whose it was.
pub(crate) fn unanswered(transport: &'static str, met: &EngineError) {
    tracing::error!(
        target: ORM,
        transport,
        outcome = "in_doubt",
        error = %error_message(met),
        "the transaction's commit was not answered; its writes may have landed",
    );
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
