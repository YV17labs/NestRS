//! The schedule port's occurrence lock, kept in the app's Postgres (feature
//! `schedule`): [`SeaOrmOccurrenceLock`] over the pool, the
//! [`SeaOrmScheduleModule`] binding that declares it, and the
//! [`ScheduleClaimsMigration`] creating its table.

mod lock;
mod migration;
mod module;

pub use lock::SeaOrmOccurrenceLock;
pub use migration::ScheduleClaimsMigration;
pub use module::SeaOrmScheduleModule;
