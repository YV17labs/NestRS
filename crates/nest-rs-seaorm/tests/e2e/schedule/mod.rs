//! The occurrence lock `SeaOrmScheduleModule` binds, against Postgres: [`lock`]
//! for its claims, [`module`] for the scheduler running over it — through an
//! outage and a lost answer, on exactly the grants its page prescribes — and
//! what the binding refuses at boot.

mod lock;
mod module;

use sea_orm_migration::{MigrationTrait, MigratorTrait};

/// The lock's table and nothing else.
pub(crate) struct ClaimsMigrator;

impl MigratorTrait for ClaimsMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(nest_rs_seaorm::ScheduleClaimsMigration)]
    }
}
