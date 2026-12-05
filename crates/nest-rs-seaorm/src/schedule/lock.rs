//! [`SeaOrmOccurrenceLock`] — the schedule port's occurrence lock over the
//! app's Postgres: one atomic `INSERT … ON CONFLICT` per occurrence, in the
//! table [`ScheduleClaimsMigration`](crate::ScheduleClaimsMigration) creates.
//!
//! A named escape of `Repo` (`data-layer.md`): framework statements on a
//! framework table, on the pool and never in a caller's transaction, so a
//! claim commits whatever the unit around the caller does.

use async_trait::async_trait;
use nest_rs_schedule::{Occurrence, OccurrenceClaim, OccurrenceLock, OccurrenceLockError};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement, Value};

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
#[derive(Clone)]
pub struct SeaOrmOccurrenceLock {
    db: DatabaseConnection,
    holder: String,
}

impl SeaOrmOccurrenceLock {
    /// A lock over the app's pool (shared, never reopened).
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            holder: holder(),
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
                Value::from(i64::try_from(occurrence.hold.as_millis()).unwrap_or(i64::MAX)),
            ],
        )
    }
}

#[async_trait]
impl OccurrenceLock for SeaOrmOccurrenceLock {
    async fn claim(&self, occurrence: &Occurrence) -> Result<OccurrenceClaim, OccurrenceLockError> {
        // A hold of none ends as it starts: every replica would win the token.
        if occurrence.hold.is_zero() {
            return Err(OccurrenceLockError::new(
                "a claim's hold is never none, and one held for none fires nothing",
            ));
        }
        match self
            .db
            .query_one_raw(self.claim_of(occurrence))
            .await
            .map_err(failed)?
        {
            Some(_) => Ok(OccurrenceClaim::Claimed),
            None => Ok(OccurrenceClaim::ClaimedElsewhere),
        }
    }

    async fn claimed(&self, token: &str) -> Result<bool, OccurrenceLockError> {
        self.db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                CLAIMED,
                [Value::from(token.to_owned())],
            ))
            .await
            .map_err(failed)?
            .ok_or_else(|| OccurrenceLockError::new("the claim's `SELECT EXISTS` answered no row"))?
            .try_get::<bool>("", "held")
            .map_err(failed)
    }
}

/// A driver's error as the lock's: the framework's, said by its SQLSTATE and
/// never by a value the statement carried.
fn failed(err: DbErr) -> OccurrenceLockError {
    OccurrenceLockError::new(RepoError::from(err))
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

    /// A hold of none is refused before anything is sent, as Redis refuses
    /// `PX 0`: a claim lapsing as it is written would be won by every replica.
    #[tokio::test]
    async fn a_claim_held_for_none_is_refused_before_it_is_sent() {
        let refused = lock()
            .claim(&Occurrence::new(
                "probe:Tasks:sweep:1",
                Duration::ZERO,
                "run",
            ))
            .await
            .expect_err("a hold of none fires nothing");
        assert!(refused.to_string().contains("never none"), "{refused}");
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
