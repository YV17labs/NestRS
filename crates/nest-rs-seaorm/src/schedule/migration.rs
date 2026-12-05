//! [`ScheduleClaimsMigration`] — the framework's migration creating the
//! occurrence lock's table. A later change to it ships as a migration of its
//! own, never as an edit of this one, which deployed databases recorded as
//! applied.

use sea_orm::{ConnectionTrait, DbErr};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager, async_trait};

/// Creates `nestrs_schedule_claims`, the table
/// [`SeaOrmOccurrenceLock`](crate::SeaOrmOccurrenceLock) claims each
/// occurrence of a `replicas = "one"` job in; registered in an app's migrator
/// beside its own migrations, by `nestrs g migration nestrs_schedule_claims`.
///
/// ```
/// use nest_rs_seaorm::ScheduleClaimsMigration;
/// use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait};
///
/// pub struct Migrator;
///
/// impl MigratorTrait for Migrator {
///     fn migrations() -> Vec<Box<dyn MigrationTrait>> {
///         vec![Box::new(ScheduleClaimsMigration)]
///     }
/// }
///
/// assert_eq!(
///     ScheduleClaimsMigration.name(),
///     "m20261205_000001_nestrs_schedule_claims"
/// );
/// ```
pub struct ScheduleClaimsMigration;

impl MigrationName for ScheduleClaimsMigration {
    fn name(&self) -> &str {
        "m20261205_000001_nestrs_schedule_claims"
    }
}

/// The token is the port's, verbatim, so one prefix lists a crate's claims or
/// a job's; the database's clock decides when a claim's hold ends.
pub(crate) const UP: &str = "CREATE TABLE nestrs_schedule_claims (
    token text PRIMARY KEY,
    claimed_by text NOT NULL,
    run text NOT NULL,
    claimed_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL
);
CREATE INDEX nestrs_schedule_claims_expiry ON nestrs_schedule_claims (expires_at);";

#[async_trait::async_trait]
impl MigrationTrait for ScheduleClaimsMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(UP)
            .await
            .map(drop)
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE nestrs_schedule_claims")
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_migration_creates_the_table_the_lock_claims_in() {
        assert!(UP.starts_with(&format!("CREATE TABLE {} (", crate::schedule::lock::TABLE)));
    }
}
