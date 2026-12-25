//! [`SeaOrmOccurrenceLock`] — the schedule port's occurrence lock over the
//! app's Postgres: one atomic `INSERT … ON CONFLICT` per occurrence, in the
//! table [`ScheduleClaimsMigration`](crate::ScheduleClaimsMigration) creates.
//!
//! A named escape of `Repo` (`data-layer.md`): framework statements on a
//! framework table, on the pool and never in a caller's transaction, so a
//! claim commits whatever the unit around the caller does, their arguments cast
//! as that file asks (CVE-2018-1058).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nest_rs_schedule::{Occurrence, OccurrenceClaim, OccurrenceLock, OccurrenceLockError};
use sea_orm::sqlx::pool::PoolConnection;
use sea_orm::sqlx::postgres::PgArguments;
use sea_orm::sqlx::query::Query;
use sea_orm::sqlx::{self, Postgres};
use sea_orm::{
    ConnAcquireErr, DatabaseConnection, DatabaseConnectionType, DbErr, QueryResult, RuntimeErr,
};
use tokio::sync::{Semaphore, TryAcquireError};

use crate::config::{DEFAULT_CONNECT_TIMEOUT, DEFAULT_STATEMENT_TIMEOUT};
use crate::statements::Statements;
use crate::{RepoError, SeaOrmConfig};

/// The table every claim is a row of, keyed by the port's token verbatim.
pub(crate) const TABLE: &str = "nestrs_schedule_claims";

/// What creates the table, as the boot refusing without it says.
const REMEDY: &str = "run `nestrs g migration nestrs_schedule_claims`, then `nestrs run db up`";

/// Each privilege a claim takes on the table, and the column the proof answers
/// it in.
const PRIVILEGES: [(&str, &str); 4] = [
    ("SELECT", "may_select"),
    ("INSERT", "may_insert"),
    ("UPDATE", "may_update"),
    ("DELETE", "may_delete"),
];

/// What grants a role every privilege a claim takes, as the boot refusing a
/// role short of one says.
const GRANT: &str = "GRANT SELECT, INSERT, UPDATE, DELETE ON nestrs_schedule_claims TO <role>";

/// One entry of a `search_path`, as Postgres's reader of an identifier list
/// delimits it: a quoted name whole, a doubled quote standing for one, or a run
/// up to the next comma or blank. Bound to the proof: its blanks are characters,
/// and a backslash in a standard string reads as the server's settings say.
const PATH_ENTRY: &str = "\"(?:[^\"]|\"\")*\"|[^, \t\n\x0B\x0C\r]+";

/// The boot's proof, in one statement. The claims table is the first relation
/// of that name the role's `search_path` names a schema of, in the path's order,
/// whether or not the role may use that schema. Each entry [`PATH_ENTRY`] (`$1`)
/// delimits is read by Postgres: `$user` as the connected role, digits as the
/// name they spell (`to_regnamespace` reads them as an OID), any other by
/// `to_regnamespace`, which unquotes, folds and truncates as the path's reader.
/// `closed_schema` is that schema where it withholds `USAGE`; `open_schema` and
/// each of [`PRIVILEGES`] say what `to_regclass` resolves for the role, and
/// `read_only` whether the session may write at all.
const PROOF: &str = r#"SELECT current_setting('transaction_read_only') = 'on' AS read_only,
    COALESCE(has_table_privilege(claims, 'SELECT'), false) AS may_select,
    COALESCE(has_table_privilege(claims, 'INSERT'), false) AS may_insert,
    COALESCE(has_table_privilege(claims, 'UPDATE'), false) AS may_update,
    COALESCE(has_table_privilege(claims, 'DELETE'), false) AS may_delete,
    (SELECT quote_ident(resolved.nspname::text)
       FROM pg_catalog.pg_class AS claimed
       JOIN pg_catalog.pg_namespace AS resolved ON resolved.oid = claimed.relnamespace
      WHERE claimed.oid = claims) AS open_schema,
    (SELECT CASE WHEN has_schema_privilege(reached.oid, 'USAGE') THEN NULL
                 ELSE quote_ident(reached.nspname::text) END
       FROM regexp_matches(current_setting('search_path'), $1, 'g')
            WITH ORDINALITY AS path(entry, nth)
       JOIN pg_catalog.pg_namespace AS reached ON reached.oid = CASE
                WHEN path.entry[1] = '"$user"'
                  OR translate(path.entry[1], 'USER', 'user') = '$user'
                    THEN (SELECT named.oid FROM pg_catalog.pg_namespace AS named
                           WHERE named.nspname = current_user)
                WHEN path.entry[1] ~ '^[0-9]+$'
                    THEN (SELECT named.oid FROM pg_catalog.pg_namespace AS named
                           WHERE named.nspname = path.entry[1])
                ELSE to_regnamespace(path.entry[1])::oid
            END
      WHERE EXISTS (SELECT 1 FROM pg_catalog.pg_class AS held
                     WHERE held.relnamespace = reached.oid
                       AND held.relname = 'nestrs_schedule_claims')
      ORDER BY path.nth
      LIMIT 1) AS closed_schema
    FROM (SELECT to_regclass('nestrs_schedule_claims')::oid AS claims) AS located"#;

/// Why the boot refuses the lock's table.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ClaimsTableError {
    /// No migration created it where the role's search path reaches.
    #[error("the schedule's claims table `{}` is missing: {}", TABLE, REMEDY)]
    Missing,
    /// The first schema on the role's search path holding it withholds `USAGE`
    /// from the role, which resolves none.
    #[error(
        "the schedule's claims table `{}` is in the schema `{}`, which withholds `USAGE` \
         from the role {} names: run `GRANT USAGE ON SCHEMA {} TO <role>`",
        TABLE,
        .schema,
        .url,
        .schema
    )]
    Hidden {
        /// The schema, as SQL writes it.
        schema: String,
        /// The variable naming the URL the pool connected with.
        url: String,
    },
    /// The first schema on the role's search path holding it withholds `USAGE`
    /// from the role, which resolves another of that name further along: replicas
    /// the first is open to would claim in a table this one never reads.
    #[error(
        "the schedule's claims table `{}` is in the schema `{}`, which withholds `USAGE` \
         from the role {} names, and that role would claim in another of that name, in the \
         schema `{}`: run `GRANT USAGE ON SCHEMA {} TO <role>` to claim where its search \
         path leads first, or take `{}` off its `search_path` to claim in `{}`",
        TABLE, .schema, .url, .open, .schema, .schema, .open
    )]
    Split {
        /// The closed schema, as SQL writes it.
        schema: String,
        /// The schema of the table the role resolves, as SQL writes it.
        open: String,
        /// The variable naming the URL the pool connected with.
        url: String,
    },
    /// The connected role lacks a privilege a claim takes.
    #[error(
        "the schedule's claims table `{}` withholds {} from the role {} names: run `{}`",
        TABLE,
        .withheld,
        .url,
        GRANT
    )]
    Withheld {
        /// The privileges lacked, each in backticks.
        withheld: String,
        /// The variable naming the URL the pool connected with.
        url: String,
    },
    /// The role's session opens read-only — a hot standby, a reader endpoint,
    /// `default_transaction_read_only` — and every claim writes.
    #[error(
        "the schedule's claims table `{}` is read-only to the role {} names, its session \
         opening with `transaction_read_only` on (a standby, a reader endpoint, or \
         `default_transaction_read_only`): point {} at a primary the role writes to",
        TABLE,
        .url,
        .url
    )]
    ReadOnly {
        /// The variable naming the URL the pool connected with.
        url: String,
    },
    /// The pool lent no connection to ask the proof on within its wait.
    #[error(
        "the pool lent no connection within {}ms, the pool's connection budget, to ask Postgres \
         for the schedule's claims table `{}`",
        .within.as_millis(),
        TABLE
    )]
    Unsent {
        /// The wait given up after.
        within: Duration,
    },
    /// Postgres did not answer the proof within the lock's wait.
    #[error(
        "Postgres did not answer within {}ms, the pool's connection and statement budgets, \
         when asked for the schedule's claims table `{}`",
        .within.as_millis(),
        TABLE
    )]
    Unanswered {
        /// The wait given up after.
        within: Duration,
    },
    /// Postgres answered with an error, or a row the proof cannot read.
    #[error(
        "could not read the schedule's claims table `{}` and its role's privileges",
        TABLE
    )]
    Unread(#[source] RepoError),
}

/// The claim, in one statement: a row for the token, inserted, or taking over
/// a row whose hold ended — so of every replica claiming one token while it is
/// held, exactly one gets a row back. Beside it, up to a hundred claims whose
/// hold ended are pruned; `SKIP LOCKED` keeps two replicas' prunes from waiting
/// on, or deadlocking over, the same rows, and the claimed token is never one
/// of them.
const CLAIM: &str = "WITH pruned AS ( \
     DELETE FROM nestrs_schedule_claims WHERE token IN ( \
     SELECT token FROM nestrs_schedule_claims \
     WHERE expires_at <= now() AND token <> $1 \
     ORDER BY expires_at LIMIT 100 \
     FOR UPDATE SKIP LOCKED)) \
     INSERT INTO nestrs_schedule_claims AS held (token, claimed_by, run, expires_at) \
     VALUES ($1, $2, $3, now() + $4::bigint::float8 * interval '1 millisecond') \
     ON CONFLICT (token) DO UPDATE SET claimed_by = EXCLUDED.claimed_by, run = EXCLUDED.run, \
     claimed_at = now(), expires_at = EXCLUDED.expires_at \
     WHERE held.expires_at <= now() \
     RETURNING true AS claimed";

/// Whether a claim on the token is still held, on the database's clock.
const CLAIMED: &str = "SELECT EXISTS ( \
     SELECT 1 FROM nestrs_schedule_claims WHERE token = $1 AND expires_at > now()) AS held";

/// A statement of the lock's: its text a constant, its values bound.
type Asked = Query<'static, Postgres, PgArguments>;

/// A connection the pool lent for one statement. Dropped before the statement
/// answered (the lock's wait past, its caller's, a shutdown, an unwind) it is
/// closed, never handed back: sqlx asks a connection dropped mid-statement
/// whether it still answers before pooling it, with no bound
/// (`.claude/upstream/sqlx.md`).
struct Lent {
    connection: PoolConnection<Postgres>,
    answered: bool,
}

impl Drop for Lent {
    fn drop(&mut self) {
        if !self.answered {
            self.connection.close_on_drop();
        }
    }
}

/// The most overrun questions one lock has in flight: the scheduler asks up to
/// a hundred at once, each of which would hold a connection of the app's pool.
/// A claim and the boot's proof take no slot, so no question delays them.
const IN_FLIGHT: usize = 4;

/// The shortest wait for a slot counted against the connection budget. A shorter
/// one would put the lock's deadline within one tick of tokio's timers, which keep
/// whole milliseconds, of the pool's own acquire timeout, and the two would race
/// for the one refusal: a slot given sooner is one free at the ask.
const SHORTEST_SLOT_WAIT: Duration = Duration::from_millis(1);

const _: () = assert!(
    SHORTEST_SLOT_WAIT.as_millis() >= 1,
    "a counted slot wait keeps the lock's deadline a whole timer tick ahead of the pool's"
);

/// Why the lock gave a statement up within its wait.
#[derive(Debug)]
enum GivenUp {
    /// Before it was sent: none of the lock's question slots came free.
    NoSlot,
    /// Before it was sent: a slot came free after `slot`, [`SHORTEST_SLOT_WAIT`]
    /// or more, and the pool lent no connection in what that left of the wait.
    SlotLate { slot: Duration },
    /// Before it was sent: the pool's acquire timeout ended its wait for a
    /// connection.
    NoConnection,
    /// Once sent: its answer did not come, so it may have run.
    Unanswered,
}

/// The longest hold sent to Postgres: enough to reach the last instant RFC 3339
/// writes from the Unix epoch, and short enough that `now()` plus it is a
/// `timestamptz` and the interval it becomes fits Postgres's microseconds.
const LONGEST_HOLD: Duration = Duration::from_millis(253_402_300_799_999);

const _: () = assert!(
    LONGEST_HOLD.as_micros() < 1 << 63,
    "the longest hold is an interval Postgres holds"
);

const _: () = assert!(
    DEFAULT_CONNECT_TIMEOUT.as_millis() + DEFAULT_STATEMENT_TIMEOUT.as_millis()
        < nest_rs_schedule::LOCK_TIMEOUT.as_millis(),
    "the pool's default budgets together answer before the scheduler's net"
);

/// Claims each occurrence of a job declared `replicas = "one"` in the app's
/// Postgres, so one replica of the deployment fires it.
///
/// A claim is one statement on `nestrs_schedule_claims`, an `INSERT … ON
/// CONFLICT (token) DO UPDATE … WHERE` the held row's hold ended, answering a
/// row only to the replica that wrote it; an overrun question is one `SELECT
/// EXISTS`. Atomic, so two replicas cannot both win; expiring with the port's
/// hold, on the database's clock; pruning claims whose hold ended as it goes.
/// Both run on the pool, outside every unit's transaction. A statement Postgres
/// refuses as a serialization failure (`40001`, which a default isolation
/// above `READ COMMITTED` raises for a claim losing a race) or a deadlock it
/// broke (`40P01`) is asked again for as long as the wait lasts. A failure
/// skips the occurrence: it is fired **at most once**.
///
/// Each answer is awaited as long as the pool's budgets allow — its wait for a
/// connection, then its `statement_timeout` — and no longer: Postgres cancels a
/// statement past its bound, but an answer it sent that never arrives is the
/// client's to give up, so a lost one costs its occurrence alone rather than
/// the scheduler's net. A pool opened without a statement bound it can read is
/// waited on as one holding the default.
///
/// Statements draw on the app's pool, at most four overrun questions in flight
/// per lock. A claim or a question waits to be sent as long as the pool waits
/// for a connection, counted from the ask; given up there, its error says it was
/// never sent, so nothing ran, and which wait ended it:
///
/// - **the connection's**, the pool's whole acquire timeout: a claim, or a
///   question whose slot was free at the ask or within a millisecond of it; one
///   given its slot later too, where the runtime stalled until that timeout had
///   passed as well as the lock's own deadline. It counts as one of the pool's
///   acquire timeouts.
/// - **the slot's**: none came free.
/// - **both**: the slot came later, and the pool lent no connection in what it
///   left. That end is the lock's own deadline, which the pool's acquire
///   timeouts leave out, as they do the slot's.
///
/// An answer given up says the statement may have run.
#[derive(Clone)]
pub struct SeaOrmOccurrenceLock {
    db: DatabaseConnection,
    holder: String,
    send_within: Duration,
    answer_within: Duration,
    in_flight: Arc<Semaphore>,
}

impl nest_rs_core::ProviderResidency for SeaOrmOccurrenceLock {
    const SINGLETON: bool = true;
}

impl SeaOrmOccurrenceLock {
    /// A lock over the app's pool (shared, never reopened).
    pub fn new(db: DatabaseConnection) -> Self {
        let send_within = send_within(&db);
        let answer_within = answer_within(&db, send_within);
        Self {
            db,
            holder: holder(),
            send_within,
            answer_within,
            in_flight: Arc::new(Semaphore::new(IN_FLIGHT)),
        }
    }

    /// The lock's budget, what one answer is awaited — the pool's wait for a
    /// connection and its statement bound together, as the refusal says — as
    /// its binding declares it under the scheduler's net.
    pub(crate) fn declared_budget() -> nest_rs_core::Budget {
        nest_rs_core::Budget::of::<Self>(
            "the SeaORM occurrence lock",
            format!(
                "the sum of {} and {}",
                SeaOrmConfig::CONNECT_TIMEOUT.var_or_field(crate::module::NAMESPACE),
                SeaOrmConfig::STATEMENT_TIMEOUT.var_or_field(crate::module::NAMESPACE)
            ),
            |lock| Some(lock.answer_within),
        )
    }

    /// `sql`'s answer, its values bound by `bound`, or why it was given up once
    /// the lock's wait is past. Its wait to be sent, for one of `slots` then for
    /// a connection, is the pool's connection budget: the pool ends its own wait
    /// for a connection, and the lock arms a timer on it only for what a slot it
    /// queued [`SHORTEST_SLOT_WAIT`] or longer for left of that budget, given up as
    /// the lock's own deadline, never as the pool's timeout. A statement Postgres
    /// refused as a serialization failure (`40001`: a default isolation above
    /// `READ COMMITTED` refuses a claim meeting a row committed or deleted after its
    /// snapshot) or a deadlock it broke (`40P01`) is sent again on the same
    /// connection while the wait lasts: each refusal rolled back, and means another
    /// transaction committed, so a fresh snapshot gets further.
    async fn answered(
        &self,
        sql: &'static str,
        slots: Option<&Semaphore>,
        bound: impl Fn(Asked) -> Asked,
    ) -> Result<Result<Option<QueryResult>, DbErr>, GivenUp> {
        let DatabaseConnectionType::SqlxPostgresPoolConnection(_) = self.db.inner else {
            return Ok(Err(DbErr::Conn(RuntimeErr::Internal(
                "Disconnected".to_owned(),
            ))));
        };
        let asked_at = tokio::time::Instant::now();
        // `Some` only for a slot queued for `SHORTEST_SLOT_WAIT` or longer: any other leaves the
        // pool its whole budget.
        let mut slot_wait = None;
        let _slot = match slots {
            Some(slots) => match slots.try_acquire() {
                Ok(slot) => Some(slot),
                Err(TryAcquireError::Closed) => return Ok(Err(slots_closed())),
                Err(TryAcquireError::NoPermits) => {
                    match tokio::time::timeout(self.send_within, slots.acquire()).await {
                        Ok(Ok(slot)) => {
                            slot_wait = Some(asked_at.elapsed())
                                .filter(|waited| *waited >= SHORTEST_SLOT_WAIT);
                            Some(slot)
                        }
                        Ok(Err(_)) => return Ok(Err(slots_closed())),
                        Err(_) => return Err(GivenUp::NoSlot),
                    }
                }
            },
            None => None,
        };
        let pool = self.db.get_postgres_connection_pool();
        let lent = match slot_wait {
            // The pool ends this wait itself, at its acquire timeout: a timer of the lock's on
            // the same budget would race it for the one refusal.
            None => crate::pool::acquire(pool).await,
            // What a slot's wait left of the budget is the lock's own deadline, which the pool's
            // acquire timeouts leave out: they count a wait of the pool's whole budget.
            Some(slot) => {
                let left = self.send_within.saturating_sub(slot);
                match tokio::time::timeout(left, crate::pool::acquire(pool)).await {
                    Ok(lent) => lent,
                    Err(_) => return Err(GivenUp::SlotLate { slot }),
                }
            }
        };
        let connection = match lent {
            Ok(connection) => connection,
            Err(sqlx::Error::PoolTimedOut) => return Err(GivenUp::NoConnection),
            Err(err) => return Ok(Err(unacquired(err))),
        };
        let mut lent = Lent {
            connection,
            answered: false,
        };
        let statements = Statements::of(&self.db);
        loop {
            lent.answered = false;
            let left = self.answer_within.saturating_sub(asked_at.elapsed());
            let asked = bound(sqlx::query(sql));
            let answer = statements
                .sent_within(sql, left, async {
                    asked
                        .fetch_optional(&mut *lent.connection)
                        .await
                        .map_err(|err| DbErr::Query(RuntimeErr::SqlxError(Arc::new(err))))
                })
                .await;
            let Some(answer) = answer else {
                return Err(GivenUp::Unanswered);
            };
            lent.answered = true;
            match answer {
                Err(err) if crate::retry::is_retryable_conflict(&err) => {}
                answer => return Ok(answer.map(|row| row.map(QueryResult::from))),
            }
        }
    }

    /// `sql`'s answer, its values bound by `bound`, given up past the pool's
    /// budgets.
    async fn ask(
        &self,
        sql: &'static str,
        slots: Option<&Semaphore>,
        bound: impl Fn(Asked) -> Asked,
    ) -> Result<Option<QueryResult>, OccurrenceLockError> {
        match self.answered(sql, slots, bound).await {
            Ok(answer) => answer.map_err(failed),
            Err(GivenUp::NoSlot) => Err(no_slot(self.send_within)),
            Err(GivenUp::SlotLate { slot }) => Err(slot_late(self.send_within, slot)),
            Err(GivenUp::NoConnection) => Err(no_connection(self.send_within)),
            Err(GivenUp::Unanswered) => Err(unanswered(self.answer_within)),
        }
    }

    /// Refuse a session that may not write, a database without the lock's
    /// table, or whose schema is closed to the role, or whose role would claim
    /// past a closed schema holding it, or may not claim in it, naming the
    /// primary, the migration or the grant: what the binding runs at boot,
    /// awaited as a claim is.
    pub(crate) async fn prove(&self) -> Result<(), ClaimsTableError> {
        let unread = |err: DbErr| ClaimsTableError::Unread(RepoError::from(err));
        let url = || SeaOrmConfig::URL.var(crate::module::NAMESPACE);
        let row = self
            .answered(PROOF, None, |proof| proof.bind(PATH_ENTRY))
            .await
            .map_err(|given_up| match given_up {
                // The proof takes no slot.
                GivenUp::NoSlot | GivenUp::SlotLate { .. } | GivenUp::NoConnection => {
                    ClaimsTableError::Unsent {
                        within: self.send_within,
                    }
                }
                GivenUp::Unanswered => ClaimsTableError::Unanswered {
                    within: self.answer_within,
                },
            })?
            .map_err(unread)?
            .ok_or(ClaimsTableError::Missing)?;
        if row.try_get::<bool>("", "read_only").map_err(unread)? {
            return Err(ClaimsTableError::ReadOnly { url: url() });
        }
        let closed = row
            .try_get::<Option<String>>("", "closed_schema")
            .map_err(unread)?;
        let open = row
            .try_get::<Option<String>>("", "open_schema")
            .map_err(unread)?;
        match (closed, open) {
            (Some(schema), Some(open)) => {
                return Err(ClaimsTableError::Split {
                    schema,
                    open,
                    url: url(),
                });
            }
            (Some(schema), None) => return Err(ClaimsTableError::Hidden { schema, url: url() }),
            (None, None) => return Err(ClaimsTableError::Missing),
            (None, Some(_)) => {}
        }
        let mut withheld = Vec::new();
        for (privilege, column) in PRIVILEGES {
            if !row.try_get::<bool>("", column).map_err(unread)? {
                withheld.push(format!("`{privilege}`"));
            }
        }
        if withheld.is_empty() {
            return Ok(());
        }
        Err(ClaimsTableError::Withheld {
            withheld: withheld.join(", "),
            url: url(),
        })
    }
}

#[async_trait]
impl OccurrenceLock for SeaOrmOccurrenceLock {
    async fn claim(&self, occurrence: &Occurrence) -> Result<OccurrenceClaim, OccurrenceLockError> {
        let claimed = self
            .ask(CLAIM, None, |claim| {
                claim
                    .bind(occurrence.token.as_str())
                    .bind(self.holder.as_str())
                    .bind(occurrence.run.as_str())
                    .bind(hold_millis(occurrence.hold))
            })
            .await?;
        match claimed {
            Some(_) => Ok(OccurrenceClaim::Claimed),
            None => Ok(OccurrenceClaim::ClaimedElsewhere),
        }
    }

    async fn claimed(&self, token: &str) -> Result<bool, OccurrenceLockError> {
        self.ask(CLAIMED, Some(&self.in_flight), |held| held.bind(token))
            .await?
            .ok_or_else(|| OccurrenceLockError::new("the claim's `SELECT EXISTS` answered no row"))?
            .try_get::<bool>("", "held")
            .map_err(failed)
    }
}

/// How long a statement on `db` waits to be sent: the pool's wait for a
/// connection, the pool module's default for a connection holding no pool.
fn send_within(db: &DatabaseConnection) -> Duration {
    crate::module::acquire_budget(db).unwrap_or(DEFAULT_CONNECT_TIMEOUT)
}

/// How long the lock awaits an answer on `db`, its wait to be sent included:
/// that wait and its statement bound together, the bound the pool module's
/// default where the pool holds none to read — a connection holding no pool, or
/// a pool opened without it, whose statements a role's setting may bound all
/// the same.
fn answer_within(db: &DatabaseConnection, send_within: Duration) -> Duration {
    send_within
        .saturating_add(crate::module::statement_bound(db).unwrap_or(DEFAULT_STATEMENT_TIMEOUT))
}

/// A driver's error as the lock's: the framework's, said by its SQLSTATE and
/// never by a value the statement carried.
fn failed(err: DbErr) -> OccurrenceLockError {
    OccurrenceLockError::new(RepoError::from(err))
}

/// Why a pool that closed, or could not connect, lent no connection, as sea-orm
/// says it for a statement of its own.
fn unacquired(err: sqlx::Error) -> DbErr {
    match err {
        sqlx::Error::PoolClosed => DbErr::ConnectionAcquire(ConnAcquireErr::ConnectionClosed),
        other => DbErr::Conn(RuntimeErr::SqlxError(Arc::new(other))),
    }
}

/// The lock's question slots closed, which nothing does: answered as a
/// connection sea-orm could not use, never an unwind.
fn slots_closed() -> DbErr {
    DbErr::Conn(RuntimeErr::Internal(
        "the occurrence lock's question slots are closed".to_owned(),
    ))
}

/// `hold` in whole milliseconds, at least one — a claim held for none lapses as
/// it is written, and every replica would win it — and at most [`LONGEST_HOLD`].
fn hold_millis(hold: Duration) -> i64 {
    i64::try_from(hold.min(LONGEST_HOLD).as_millis())
        .unwrap_or(i64::MAX)
        .max(1)
}

/// A question given up waiting for one of the lock's slots: nothing ran.
fn no_slot(within: Duration) -> OccurrenceLockError {
    OccurrenceLockError::new(format!(
        "the statement was not sent within {}ms, the pool's connection budget: the lock's \
         overrun questions in flight left it no slot, so nothing ran",
        within.as_millis()
    ))
}

/// A question given its slot late, then given up waiting for a connection in
/// what the budget had left: nothing ran.
fn slot_late(within: Duration, slot: Duration) -> OccurrenceLockError {
    let within_ms = within.as_millis();
    let slot_ms = slot.as_millis().min(within_ms);
    OccurrenceLockError::new(format!(
        "the statement was not sent within {within_ms}ms, the pool's connection budget: the \
         lock's overrun questions in flight left it a slot after {slot_ms}ms, and the pool lent \
         no connection in the {}ms left, so nothing ran",
        within_ms - slot_ms
    ))
}

/// A statement given up waiting for a connection: nothing ran.
fn no_connection(within: Duration) -> OccurrenceLockError {
    OccurrenceLockError::new(format!(
        "the statement was not sent within {}ms, the pool's connection budget: the pool lent \
         no connection, so nothing ran",
        within.as_millis()
    ))
}

/// An answer given up: the statement may have run.
fn unanswered(within: Duration) -> OccurrenceLockError {
    OccurrenceLockError::new(format!(
        "Postgres did not answer within {}ms, the pool's connection and statement \
         budgets: the statement may have run, so the occurrence is skipped",
        within.as_millis()
    ))
}

/// What a claim records about the process that wrote it — for an operator
/// reading the row during an incident, never for the claim, which decides on
/// the row alone. `HOSTNAME` is the platform's (a container's, a pod's), not a
/// framework variable.
#[expect(
    clippy::disallowed_methods,
    reason = "HOSTNAME is the platform's variable, not a framework setting the env prefix renames"
)]
fn holder() -> String {
    match std::env::var("HOSTNAME") {
        Ok(host) if !host.is_empty() => format!("{host}:{}", std::process::id()),
        _ => format!("pid:{}", std::process::id()),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use nest_rs_core::connection_pool::ConnectionPool as _;

    use super::*;

    /// A pool's wait whose end a test reads to the instant: sqlx also checks its
    /// deadline on the real clock, which a paused one does not hold.
    const PAST_ANY_STALL: Duration = Duration::from_secs(3_600);

    fn lock() -> SeaOrmOccurrenceLock {
        SeaOrmOccurrenceLock::new(DatabaseConnection::default())
    }

    /// A connection holding no pool has none to claim on, so the claim fails
    /// where sea-orm's accessor would panic.
    #[tokio::test]
    async fn a_connection_holding_no_pool_fails_the_claim() {
        lock()
            .claim(&Occurrence::new(
                "probe:NoPool:sweep:1000",
                Duration::from_secs(90),
                "run-a",
            ))
            .await
            .expect_err("a connection holding no pool claims nothing");
    }

    /// A connection holding no pool fails each statement as sea-orm fails one
    /// of its own on it.
    #[tokio::test]
    async fn a_connection_holding_no_pool_answers_disconnected() {
        let answer = lock()
            .answered(CLAIMED, None, |held| held.bind("probe:NoPool:sweep:1000"))
            .await;
        assert!(
            matches!(
                &answer,
                Ok(Err(DbErr::Conn(RuntimeErr::Internal(why)))) if why == "Disconnected"
            ),
            "{answer:?}"
        );
    }

    /// A pool that closed, or whose connect fails for a reason sqlx does not
    /// retry, answers each statement at once with that cause, as sea-orm does
    /// for one of its own: never as a statement the pool lent no connection, and
    /// no acquire timeout.
    #[tokio::test]
    async fn a_pool_closed_or_failing_to_connect_answers_as_sea_orm_does() {
        let budget = Duration::from_secs(5);
        let closed = pool(budget, None).await;
        closed.get_postgres_connection_pool().close().await;
        let no_socket = "postgres://nestrs@localhost/nowhere?host=/nonexistent";
        let unconnected = pool_at(no_socket, budget, None).await;
        for db in [closed, unconnected] {
            let sea_orm = db.ping().await.expect_err("the pool lends no connection");
            let cause = nest_rs_core::error_message(&RepoError::from(sea_orm));
            let observed = crate::pool::SeaOrmPool::observed(&db).expect("a Postgres pool");
            let before = observed.timeouts();
            let lock = SeaOrmOccurrenceLock::new(db);

            let claim = lock
                .claim(&Occurrence::new(
                    "probe:NoPool:sweep:1000",
                    Duration::from_secs(90),
                    "run-a",
                ))
                .await
                .expect_err("no connection to claim on");
            assert_eq!(nest_rs_core::error_message(&claim), cause);
            let question = lock
                .claimed("probe:NoPool:sweep:1000")
                .await
                .expect_err("no connection to ask on");
            assert_eq!(nest_rs_core::error_message(&question), cause);
            let proof = lock
                .prove()
                .await
                .expect_err("no connection to prove the table on");
            assert_eq!(
                nest_rs_core::error_message(&proof),
                format!("{proof}: {cause}")
            );
            assert!(matches!(proof, ClaimsTableError::Unread(_)), "{proof:?}");
            assert_eq!(observed.timeouts(), before, "{cause}");
        }
    }

    /// A statement that queued for no slot waits for a connection on the pool's
    /// acquire timeout alone, and the wait it ended is said and counted once for
    /// each statement the lock sends. The lock is forged with a wait shorter than
    /// its pool's, which none built by `new` holds: a timer of the lock's own would
    /// end each wait there.
    #[tokio::test(start_paused = true)]
    async fn a_connection_wait_is_the_pools_alone_to_end_and_each_statement_is_said_and_counted_once()
     {
        let send_within = Duration::from_millis(50);
        let db = pool(PAST_ANY_STALL, None).await;
        let observed = crate::pool::SeaOrmPool::observed(&db).expect("a Postgres pool");
        let before = observed.timeouts();
        let lock = SeaOrmOccurrenceLock {
            send_within,
            ..SeaOrmOccurrenceLock::new(db)
        };

        let asked_at = tokio::time::Instant::now();
        let claim = lock
            .claim(&Occurrence::new(
                "probe:NoConnection:sweep:1000",
                Duration::from_secs(90),
                "run-a",
            ))
            .await
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(asked_at.elapsed(), PAST_ANY_STALL, "{claim}");
        assert_eq!(claim.to_string(), no_connection(send_within).to_string());
        assert_eq!(observed.timeouts(), before + 1, "{claim}");

        let asked_at = tokio::time::Instant::now();
        let question = lock
            .claimed("probe:NoConnection:sweep:1000")
            .await
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(asked_at.elapsed(), PAST_ANY_STALL, "{question}");
        assert_eq!(question.to_string(), no_connection(send_within).to_string());
        assert_eq!(observed.timeouts(), before + 2, "{question}");

        let asked_at = tokio::time::Instant::now();
        let proof = lock.prove().await;
        assert_eq!(asked_at.elapsed(), PAST_ANY_STALL, "{proof:?}");
        assert!(
            matches!(proof, Err(ClaimsTableError::Unsent { within }) if within == send_within),
            "{proof:?}"
        );
        assert_eq!(observed.timeouts(), before + 3, "{proof:?}");
    }

    /// A statement never sent says so, and what it waited for that never came.
    #[test]
    fn a_statement_never_sent_is_said_in_one_sentence_per_cause() {
        assert_eq!(
            no_connection(Duration::from_secs(1)).to_string(),
            "the statement was not sent within 1000ms, the pool's connection budget: the pool \
             lent no connection, so nothing ran"
        );
        assert_eq!(
            no_slot(Duration::from_secs(1)).to_string(),
            "the statement was not sent within 1000ms, the pool's connection budget: the lock's \
             overrun questions in flight left it no slot, so nothing ran"
        );
        assert_eq!(
            slot_late(Duration::from_secs(10), Duration::from_millis(9_995)).to_string(),
            "the statement was not sent within 10000ms, the pool's connection budget: the \
             lock's overrun questions in flight left it a slot after 9995ms, and the pool lent \
             no connection in the 5ms left, so nothing ran"
        );
        assert_eq!(
            slot_late(Duration::from_secs(1), Duration::from_millis(1_100)).to_string(),
            "the statement was not sent within 1000ms, the pool's connection budget: the lock's \
             overrun questions in flight left it a slot after 1000ms, and the pool lent no \
             connection in the 0ms left, so nothing ran"
        );
    }

    /// A wait the clock cannot add is handed to each timer whole: a question that
    /// queued for its slot reaches the pool and fails as a pool lending no
    /// connection does, where adding the wait to an instant would unwind.
    #[tokio::test(start_paused = true)]
    async fn a_wait_the_clock_cannot_add_still_reaches_the_pool() {
        let db = pool(Duration::from_millis(50), None).await;
        let lock = SeaOrmOccurrenceLock {
            send_within: Duration::MAX,
            answer_within: Duration::MAX,
            ..SeaOrmOccurrenceLock::new(db)
        };
        every_slot_taken_for(&lock, Duration::from_millis(100)).await;
        let refused = lock
            .claimed("probe:EndlessWait:sweep:1000")
            .await
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(
            refused.to_string(),
            no_connection(Duration::MAX).to_string()
        );
    }

    /// Every one of `lock`'s question slots, held until dropped.
    async fn every_slot_taken(lock: &SeaOrmOccurrenceLock) -> tokio::sync::OwnedSemaphorePermit {
        Arc::clone(&lock.in_flight)
            .acquire_many_owned(IN_FLIGHT as u32)
            .await
            .expect("the cap is never closed")
    }

    /// Every one of `lock`'s question slots, held for `wait` from the next await.
    async fn every_slot_taken_for(lock: &SeaOrmOccurrenceLock, wait: Duration) {
        let taken = every_slot_taken(lock).await;
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            drop(taken);
        });
    }

    /// A question asked of `lock` with every slot taken, given one `wait` after the
    /// ask on a clock moved by hand, so its slot's wait is `wait` to the nanosecond
    /// (a paused `sleep` wakes on a whole millisecond); handed back as it waits for
    /// its connection.
    async fn asked_and_given_a_slot_after(
        lock: &SeaOrmOccurrenceLock,
        wait: Duration,
    ) -> tokio::task::JoinHandle<Result<bool, OccurrenceLockError>> {
        let taken = every_slot_taken(lock).await;
        let asking = tokio::spawn({
            let lock = lock.clone();
            async move { lock.claimed("probe:SlotGiven:sweep:1000").await }
        });
        tokio::task::yield_now().await;
        tokio::time::advance(wait).await;
        drop(taken);
        tokio::task::yield_now().await;
        asking
    }

    /// An overrun question waits for one of the lock's slots as long as the pool
    /// waits for a connection: with every slot taken it is given up then, saying
    /// it was never sent.
    #[tokio::test(start_paused = true)]
    async fn a_question_waiting_for_a_slot_is_given_up_within_the_pools_connection_wait() {
        let db = pool(Duration::from_secs(5), None).await;
        let lock = SeaOrmOccurrenceLock {
            send_within: Duration::from_millis(50),
            ..SeaOrmOccurrenceLock::new(db)
        };
        let _taken = every_slot_taken(&lock).await;
        let refused = tokio::time::timeout(
            Duration::from_secs(2),
            lock.claimed("probe:CapTaken:sweep:1000"),
        )
        .await
        .expect("a question waiting for a slot is given up within the pool's connection wait")
        .expect_err("a question given up fails");
        assert_eq!(
            refused.to_string(),
            no_slot(Duration::from_millis(50)).to_string()
        );
    }

    /// A wait for a slot is counted once: the connection a question waits for
    /// next gets what the budget has left. Given up then, it says both waits,
    /// and the pool's acquire timeouts leave it out: the pool was not given its
    /// budget.
    #[tokio::test(start_paused = true)]
    async fn a_question_given_its_slot_late_says_both_waits_and_is_no_pool_timeout() {
        let db = pool(PAST_ANY_STALL, None).await;
        let observed = crate::pool::SeaOrmPool::observed(&db).expect("a Postgres pool");
        let before = observed.timeouts();
        let lock = SeaOrmOccurrenceLock {
            send_within: Duration::from_secs(1),
            ..SeaOrmOccurrenceLock::new(db)
        };
        every_slot_taken_for(&lock, Duration::from_millis(600)).await;
        let asked_at = tokio::time::Instant::now();
        let refused = lock
            .claimed("probe:SlotThenPool:sweep:1000")
            .await
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(asked_at.elapsed(), Duration::from_secs(1), "{refused}");
        assert_eq!(
            refused.to_string(),
            slot_late(Duration::from_secs(1), Duration::from_millis(600)).to_string()
        );
        assert_eq!(observed.timeouts(), before, "{refused}");
    }

    /// A question given its slot late whose pool still waits its whole budget is
    /// the pool's timeout, as a claim's is: said in the same sentence, its slot's
    /// wait left out, and counted once.
    #[tokio::test(start_paused = true)]
    async fn a_question_given_its_slot_late_is_refused_as_a_claim_is_once_the_pool_timed_out() {
        let (slot, send_within) = (Duration::from_millis(100), PAST_ANY_STALL * 2);
        let db = pool(PAST_ANY_STALL, None).await;
        let observed = crate::pool::SeaOrmPool::observed(&db).expect("a Postgres pool");
        let before = observed.timeouts();
        let lock = SeaOrmOccurrenceLock {
            send_within,
            ..SeaOrmOccurrenceLock::new(db)
        };
        every_slot_taken_for(&lock, slot).await;
        let asked_at = tokio::time::Instant::now();
        let refused = lock
            .claimed("probe:SlotThenPoolTimeout:sweep:1000")
            .await
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(
            asked_at.elapsed(),
            slot + PAST_ANY_STALL,
            "the question queued, then the pool waited its whole budget: {refused}"
        );
        assert_eq!(refused.to_string(), no_connection(send_within).to_string());
        assert_eq!(observed.timeouts(), before + 1, "{refused}");
    }

    /// A slot given within a millisecond of the ask is one free at it: the lock
    /// arms no timer of its own, and the pool's acquire timeout ends the wait, said
    /// and counted as a claim's. The lock is forged with a wait shorter than its
    /// pool's, where a timer of its own would end the wait as a slot given late.
    #[tokio::test(start_paused = true)]
    async fn a_question_given_its_slot_within_a_millisecond_is_refused_and_counted_as_a_claim_is() {
        let send_within = Duration::from_secs(1);
        let db = pool(PAST_ANY_STALL, None).await;
        let observed = crate::pool::SeaOrmPool::observed(&db).expect("a Postgres pool");
        let before = observed.timeouts();
        let lock = SeaOrmOccurrenceLock {
            send_within,
            ..SeaOrmOccurrenceLock::new(db)
        };
        let asking =
            asked_and_given_a_slot_after(&lock, SHORTEST_SLOT_WAIT - Duration::from_nanos(1)).await;
        let refused = asking
            .await
            .expect("the question does not unwind")
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(refused.to_string(), no_connection(send_within).to_string());
        assert_eq!(observed.timeouts(), before + 1, "{refused}");
    }

    /// A slot's wait of a whole millisecond is counted: the connection gets what it
    /// left of the budget, the refusal says both waits, and the pool's acquire
    /// timeouts leave it out. On a lock built as `new` builds it, its deadline is one
    /// timer tick ahead of the pool's own, the closest the two ever are, and it is
    /// the one that ends the wait.
    #[tokio::test(start_paused = true)]
    async fn a_question_given_its_slot_after_a_whole_millisecond_says_both_waits_and_is_no_pool_timeout()
     {
        let db = pool(PAST_ANY_STALL, None).await;
        let observed = crate::pool::SeaOrmPool::observed(&db).expect("a Postgres pool");
        let before = observed.timeouts();
        let lock = SeaOrmOccurrenceLock::new(db);
        let asking = asked_and_given_a_slot_after(&lock, SHORTEST_SLOT_WAIT).await;
        let refused = asking
            .await
            .expect("the question does not unwind")
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(
            refused.to_string(),
            slot_late(PAST_ANY_STALL, SHORTEST_SLOT_WAIT).to_string()
        );
        assert_eq!(observed.timeouts(), before, "{refused}");
    }

    /// A runtime stalled past both deadlines, the lock's and the pool's own, reads
    /// the pool's answer first: the pool waited its whole budget, so the refusal is
    /// its timeout, said and counted as a claim's, on a lock built as `new` builds
    /// it.
    #[tokio::test(start_paused = true)]
    async fn a_question_polled_past_both_its_deadlines_is_refused_as_the_pools_timeout() {
        let db = pool(PAST_ANY_STALL, None).await;
        let observed = crate::pool::SeaOrmPool::observed(&db).expect("a Postgres pool");
        let before = observed.timeouts();
        let lock = SeaOrmOccurrenceLock::new(db);
        let asking = asked_and_given_a_slot_after(&lock, Duration::from_millis(600)).await;
        tokio::time::advance(PAST_ANY_STALL * 2).await;
        let refused = asking
            .await
            .expect("the question does not unwind")
            .expect_err("nothing listens for the pool to connect to");
        assert_eq!(
            refused.to_string(),
            no_connection(PAST_ANY_STALL).to_string()
        );
        assert_eq!(observed.timeouts(), before + 1, "{refused}");
    }

    /// The cap is the overrun questions' alone: with every slot taken, a claim
    /// still reaches the pool, and is refused as a pool lending no connection
    /// refuses, never for a slot.
    #[tokio::test(start_paused = true)]
    async fn with_every_question_slot_taken_a_claim_still_reaches_the_pool() {
        let db = pool(Duration::from_millis(50), None).await;
        let lock = SeaOrmOccurrenceLock {
            answer_within: Duration::from_secs(2),
            ..SeaOrmOccurrenceLock::new(db)
        };
        let _taken = every_slot_taken(&lock).await;
        let refused = tokio::time::timeout(
            Duration::from_secs(1),
            lock.claim(&Occurrence::new(
                "probe:CapTaken:sweep:1000",
                Duration::from_secs(90),
                "run-a",
            )),
        )
        .await
        .expect("a claim takes no slot, so it reaches the pool before the lock's budget")
        .expect_err("nothing listens for the pool to connect to");
        assert_eq!(
            refused.to_string(),
            no_connection(Duration::from_millis(50)).to_string()
        );
    }

    /// A hold is sent as whole milliseconds, never none and never past what
    /// Postgres's clock holds.
    #[test]
    fn a_hold_is_sent_between_a_millisecond_and_the_longest_postgres_holds() {
        assert_eq!(hold_millis(Duration::from_micros(500)), 1);
        assert_eq!(hold_millis(Duration::ZERO), 1);
        assert_eq!(hold_millis(Duration::from_secs(90)), 90_000);
        assert_eq!(hold_millis(Duration::MAX), 253_402_300_799_999);
        assert_eq!(
            hold_millis(Duration::from_millis(u64::MAX)),
            253_402_300_799_999
        );
    }

    /// A lazy pool on nothing that listens, waiting `acquire` for a connection
    /// and bounding its statements to `statement` when given.
    async fn pool(acquire: Duration, statement: Option<Duration>) -> DatabaseConnection {
        pool_at("postgres://nestrs@127.0.0.1:1/nowhere", acquire, statement).await
    }

    /// [`pool`], on `url`.
    async fn pool_at(
        url: &str,
        acquire: Duration,
        statement: Option<Duration>,
    ) -> DatabaseConnection {
        let mut options = sea_orm::ConnectOptions::new(url);
        options.connect_lazy(true).acquire_timeout(acquire);
        if let Some(statement) = statement {
            options.statement_timeout(statement);
        }
        sea_orm::Database::connect(options)
            .await
            .expect("a lazy pool dials nothing")
    }

    /// A statement waits to be sent for the pool's wait for a connection, and its
    /// answer is awaited for that wait and its statement bound together.
    #[tokio::test]
    async fn an_answer_is_awaited_for_the_pools_two_budgets_together() {
        let db = pool(Duration::from_secs(2), Some(Duration::from_secs(3))).await;
        let lock = SeaOrmOccurrenceLock::new(db);
        assert_eq!(lock.send_within, Duration::from_secs(2));
        assert_eq!(lock.answer_within, Duration::from_secs(5));
    }

    /// A pool opened without a statement bound — whose statements a role's
    /// setting may bound all the same — is awaited as one holding the default.
    #[tokio::test]
    async fn a_pool_with_no_statement_bound_is_awaited_as_one_holding_the_default() {
        let db = pool(Duration::from_secs(2), None).await;
        assert_eq!(
            SeaOrmOccurrenceLock::new(db).answer_within,
            Duration::from_secs(2) + DEFAULT_STATEMENT_TIMEOUT
        );
    }

    /// A connection holding no pool has no budgets to read, so its statements
    /// wait, and their answers are awaited, for the pool module's defaults.
    #[test]
    fn a_connection_holding_no_pool_is_awaited_for_the_pools_defaults() {
        assert_eq!(lock().send_within, DEFAULT_CONNECT_TIMEOUT);
        assert_eq!(
            lock().answer_within,
            DEFAULT_CONNECT_TIMEOUT + DEFAULT_STATEMENT_TIMEOUT
        );
    }

    /// A claim given up says so in one sentence, naming the wait it gave up
    /// after.
    #[test]
    fn an_answer_given_up_is_said_in_one_sentence() {
        assert_eq!(
            unanswered(Duration::from_millis(2_000)).to_string(),
            "Postgres did not answer within 2000ms, the pool's connection and statement \
             budgets: the statement may have run, so the occurrence is skipped"
        );
    }

    /// The proof asks Postgres for each privilege the page's grant names, and
    /// the grant the refusal prints names each the proof asks for.
    #[test]
    fn the_proof_asks_every_privilege_the_grant_names() {
        for (privilege, column) in PRIVILEGES {
            assert!(
                PROOF.contains(&format!("has_table_privilege(claims, '{privilege}')")),
                "{PROOF}"
            );
            assert!(PROOF.contains(&format!("AS {column}")), "{PROOF}");
        }
        let names: Vec<&str> = PRIVILEGES.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            GRANT,
            format!("GRANT {} ON {TABLE} TO <role>", names.join(", "))
        );
    }

    /// A role short of a claim is told what it lacks, the variable naming the
    /// URL it connected with, and the grant to run.
    #[test]
    fn a_table_withholding_privileges_names_them_and_the_grant() {
        let withheld = ClaimsTableError::Withheld {
            withheld: "`UPDATE`, `DELETE`".into(),
            url: "X".into(),
        };
        assert_eq!(
            withheld.to_string(),
            "the schedule's claims table `nestrs_schedule_claims` withholds `UPDATE`, `DELETE` \
             from the role X names: run `GRANT SELECT, INSERT, UPDATE, DELETE ON \
             nestrs_schedule_claims TO <role>`"
        );
    }

    /// A proof given up names the wait it gave up after and the table it asked
    /// for.
    #[test]
    fn a_proof_given_up_names_the_wait_and_the_table() {
        let unanswered = ClaimsTableError::Unanswered {
            within: Duration::from_secs(2),
        };
        assert_eq!(
            unanswered.to_string(),
            "Postgres did not answer within 2000ms, the pool's connection and statement \
             budgets, when asked for the schedule's claims table `nestrs_schedule_claims`"
        );
    }

    /// A proof never sent names the wait it gave up after and the table it was
    /// to ask for.
    #[test]
    fn a_proof_never_sent_names_the_wait_and_the_table() {
        let unsent = ClaimsTableError::Unsent {
            within: Duration::from_secs(2),
        };
        assert_eq!(
            unsent.to_string(),
            "the pool lent no connection within 2000ms, the pool's connection budget, to ask \
             Postgres for the schedule's claims table `nestrs_schedule_claims`"
        );
    }

    /// A table in a schema closed to the role names that schema and the grant
    /// opening it, never the migration.
    #[test]
    fn a_table_in_a_schema_closed_to_the_role_names_the_schema_and_its_grant() {
        let hidden = ClaimsTableError::Hidden {
            schema: "app".into(),
            url: "X".into(),
        };
        assert_eq!(
            hidden.to_string(),
            "the schedule's claims table `nestrs_schedule_claims` is in the schema `app`, which \
             withholds `USAGE` from the role X names: run `GRANT USAGE ON SCHEMA app TO <role>`"
        );
    }

    /// A table behind a closed schema, where the role resolves another of that
    /// name, names both schemas and both remedies.
    #[test]
    fn a_table_behind_a_closed_schema_names_both_schemas_and_both_remedies() {
        let split = ClaimsTableError::Split {
            schema: "tenant".into(),
            open: "public".into(),
            url: "X".into(),
        };
        assert_eq!(
            split.to_string(),
            "the schedule's claims table `nestrs_schedule_claims` is in the schema `tenant`, \
             which withholds `USAGE` from the role X names, and that role would claim in \
             another of that name, in the schema `public`: run `GRANT USAGE ON SCHEMA tenant \
             TO <role>` to claim where its search path leads first, or take `tenant` off its \
             `search_path` to claim in `public`"
        );
    }

    /// A proof Postgres answered with an error, or a row it cannot read, names
    /// the table it asked for and keeps the cause in its chain.
    #[test]
    fn a_proof_postgres_could_not_read_names_the_table() {
        let unread = ClaimsTableError::Unread(RepoError::from(DbErr::Conn(RuntimeErr::Internal(
            "Disconnected".to_owned(),
        ))));
        assert_eq!(
            unread.to_string(),
            "could not read the schedule's claims table `nestrs_schedule_claims` and its \
             role's privileges"
        );
        assert!(std::error::Error::source(&unread).is_some());
    }

    /// A session opening read-only names the variable to point at a primary.
    #[test]
    fn a_session_opening_read_only_names_the_variable_to_point_at_a_primary() {
        assert_eq!(
            ClaimsTableError::ReadOnly { url: "X".into() }.to_string(),
            "the schedule's claims table `nestrs_schedule_claims` is read-only to the role X \
             names, its session opening with `transaction_read_only` on (a standby, a reader \
             endpoint, or `default_transaction_read_only`): point X at a primary the role \
             writes to"
        );
    }

    /// A missing table names the migration creating it.
    #[test]
    fn a_missing_table_names_the_migration() {
        assert_eq!(
            ClaimsTableError::Missing.to_string(),
            "the schedule's claims table `nestrs_schedule_claims` is missing: run `nestrs g \
             migration nestrs_schedule_claims`, then `nestrs run db up`"
        );
    }

    /// A refused claim reaches the scheduler as the framework's database
    /// failure, naming no value a statement carried.
    #[test]
    fn a_refused_claim_names_no_value() {
        let printed = nest_rs_testing::printed(&failed(crate::error::tests::taken_email()));
        assert!(printed.contains("23505"), "{printed}");
        assert!(!printed.contains("ada@example.com"), "{printed}");
    }
}
