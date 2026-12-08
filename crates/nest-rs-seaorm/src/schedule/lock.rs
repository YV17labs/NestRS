//! [`SeaOrmOccurrenceLock`] — the schedule port's occurrence lock over the
//! app's Postgres: one atomic `INSERT … ON CONFLICT` per occurrence, in the
//! table [`ScheduleClaimsMigration`](crate::ScheduleClaimsMigration) creates.
//!
//! A named escape of `Repo` (`data-layer.md`): framework statements on a
//! framework table, on the pool and never in a caller's transaction, so a
//! claim commits whatever the unit around the caller does.

use std::time::Duration;

use async_trait::async_trait;
use nest_rs_schedule::{Occurrence, OccurrenceClaim, OccurrenceLock, OccurrenceLockError};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, DbErr, QueryResult, Statement, Value,
};

use crate::RepoError;

/// The table every claim is a row of, keyed by the port's token verbatim.
pub(crate) const TABLE: &str = "nestrs_schedule_claims";

/// What creates the table, as the boot refusing without it says.
const REMEDY: &str = "run `nestrs g migration nestrs_schedule_claims`, then `nestrs run db up`";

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
     VALUES ($1, $2, $3, now() + $4::bigint * interval '1 millisecond') \
     ON CONFLICT (token) DO UPDATE SET claimed_by = EXCLUDED.claimed_by, run = EXCLUDED.run, \
     claimed_at = now(), expires_at = EXCLUDED.expires_at \
     WHERE held.expires_at <= now() \
     RETURNING true AS claimed";

/// Whether a claim on the token is still held, on the database's clock.
const CLAIMED: &str = "SELECT EXISTS ( \
     SELECT 1 FROM nestrs_schedule_claims WHERE token = $1 AND expires_at > now()) AS held";

/// The longest hold sent to Postgres: enough to reach the last instant RFC 3339
/// writes from the Unix epoch, and short enough that `now()` plus it is a
/// `timestamptz` and the interval it becomes fits Postgres's microseconds.
const LONGEST_HOLD: Duration = Duration::from_millis(253_402_300_799_999);

const _: () = assert!(
    LONGEST_HOLD.as_micros() < 1 << 63,
    "the longest hold is an interval Postgres holds"
);

/// Claims each occurrence of a job declared `replicas = "one"` in the app's
/// Postgres, so one replica of the deployment fires it.
///
/// A claim is one statement on `nestrs_schedule_claims`, an `INSERT … ON
/// CONFLICT (token) DO UPDATE … WHERE` the held row's hold ended, answering a
/// row only to the replica that wrote it; an overrun question is one `SELECT
/// EXISTS`. Atomic, so two replicas cannot both win; expiring with the port's
/// hold, on the database's clock; pruning claims whose hold ended as it goes.
/// Both run on the pool, outside every unit's transaction. A failure skips the
/// occurrence: it is fired **at most once**.
///
/// Each answer is awaited as long as the pool's budgets allow — its wait for a
/// connection, then its `statement_timeout` — and no longer: Postgres cancels a
/// statement past its bound, but an answer it sent that never arrives is the
/// client's to give up, so a lost one costs its occurrence alone rather than
/// the scheduler's net. A pool opened without a statement bound is waited on
/// to that net.
#[derive(Clone)]
pub struct SeaOrmOccurrenceLock {
    db: DatabaseConnection,
    holder: String,
    answer_within: Option<Duration>,
}

impl SeaOrmOccurrenceLock {
    /// A lock over the app's pool (shared, never reopened).
    pub fn new(db: DatabaseConnection) -> Self {
        let answer_within = answer_within(&db);
        Self {
            db,
            holder: holder(),
            answer_within,
        }
    }

    /// `statement`'s answer, given up past the pool's budgets.
    async fn ask(&self, statement: Statement) -> Result<Option<QueryResult>, OccurrenceLockError> {
        let asked = self.db.query_one_raw(statement);
        let Some(within) = self.answer_within else {
            return asked.await.map_err(failed);
        };
        match tokio::time::timeout(within, asked).await {
            Ok(answered) => answered.map_err(failed),
            Err(_elapsed) => Err(unanswered(within)),
        }
    }

    /// Refuse a database without the lock's table, naming the migration
    /// creating it — what the binding runs at boot.
    pub(crate) async fn prove(&self) -> anyhow::Result<()> {
        let present = self
            .db
            .query_one_raw(Statement::from_string(
                DbBackend::Postgres,
                format!("SELECT to_regclass('{TABLE}') IS NOT NULL AS present"),
            ))
            .await
            .and_then(|row| match row {
                Some(row) => row.try_get::<bool>("", "present"),
                None => Ok(false),
            })
            .map_err(RepoError::from)
            .map_err(|err| {
                anyhow::Error::new(err)
                    .context("SeaOrmScheduleModule: could not read whether the claims table exists")
            })?;
        if !present {
            anyhow::bail!("the schedule's claims table `{TABLE}` is missing: {REMEDY}");
        }
        Ok(())
    }

    /// The claim on `occurrence`, its values on parameters of their own.
    fn claim_of(&self, occurrence: &Occurrence) -> Statement {
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            CLAIM,
            [
                Value::from(occurrence.token.clone()),
                Value::from(self.holder.clone()),
                Value::from(occurrence.run.clone()),
                Value::from(hold_millis(occurrence.hold)),
            ],
        )
    }
}

#[async_trait]
impl OccurrenceLock for SeaOrmOccurrenceLock {
    async fn claim(&self, occurrence: &Occurrence) -> Result<OccurrenceClaim, OccurrenceLockError> {
        match self.ask(self.claim_of(occurrence)).await? {
            Some(_) => Ok(OccurrenceClaim::Claimed),
            None => Ok(OccurrenceClaim::ClaimedElsewhere),
        }
    }

    async fn claimed(&self, token: &str) -> Result<bool, OccurrenceLockError> {
        self.ask(Statement::from_sql_and_values(
            DbBackend::Postgres,
            CLAIMED,
            [Value::from(token.to_owned())],
        ))
        .await?
        .ok_or_else(|| OccurrenceLockError::new("the claim's `SELECT EXISTS` answered no row"))?
        .try_get::<bool>("", "held")
        .map_err(failed)
    }
}

/// How long the lock awaits an answer on `db`: the pool's wait for a
/// connection and its statement bound together; `None` without either.
fn answer_within(db: &DatabaseConnection) -> Option<Duration> {
    Some(crate::module::acquire_budget(db)?.saturating_add(crate::module::statement_bound(db)?))
}

/// A driver's error as the lock's: the framework's, said by its SQLSTATE and
/// never by a value the statement carried.
fn failed(err: DbErr) -> OccurrenceLockError {
    OccurrenceLockError::new(RepoError::from(err))
}

/// `hold` in whole milliseconds, at least one — a claim held for none lapses as
/// it is written, and every replica would win it — and at most [`LONGEST_HOLD`].
fn hold_millis(hold: Duration) -> i64 {
    i64::try_from(hold.min(LONGEST_HOLD).as_millis())
        .unwrap_or(i64::MAX)
        .max(1)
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

    use super::*;

    fn lock() -> SeaOrmOccurrenceLock {
        SeaOrmOccurrenceLock::new(DatabaseConnection::default())
    }

    /// The token, the holder, the run and the hold each ride a parameter:
    /// nothing a job's identity holds is spliced into the statement.
    #[test]
    fn a_claim_carries_the_token_verbatim_on_a_parameter_of_its_own() {
        let token = "features:AudioTasks:sweep:1789000000000";
        let claim = lock().claim_of(&Occurrence::new(token, Duration::from_secs(90), "run-a"));
        assert!(!claim.sql.contains(token), "{}", claim.sql);
        let values = claim.values.expect("the claim is parameterised").0;
        assert_eq!(values[0], Value::from(token.to_owned()));
        assert_eq!(values[2], Value::from("run-a".to_owned()));
        assert_eq!(values[3], Value::from(90_000_i64));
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

    /// A connection holding no pool has no budgets to read, so its answers
    /// are waited on to the scheduler's net.
    #[test]
    fn a_connection_holding_no_pool_is_waited_on_to_the_schedulers_net() {
        assert_eq!(lock().answer_within, None);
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

    /// A refused claim reaches the scheduler as the framework's database
    /// failure, naming no value a statement carried.
    #[test]
    fn a_refused_claim_names_no_value() {
        let printed = nest_rs_testing::printed(&failed(crate::error::tests::taken_email()));
        assert!(printed.contains("23505"), "{printed}");
        assert!(!printed.contains("ada@example.com"), "{printed}");
    }
}
