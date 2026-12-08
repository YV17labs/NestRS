//! [`SeaOrmScheduleModule`] — the Postgres binding of the schedule port's
//! occurrence lock. A bare import, which imports the [`SeaOrmModule`] opening
//! its pool: it declares [`SeaOrmOccurrenceLock`] as the `dyn OccurrenceLock` a
//! job declared `replicas = "one"` claims its occurrences through. Enabled by
//! the `schedule` feature.

use std::sync::Arc;

use nest_rs_core::{Collecting, ContainerBuilder, Module, Net, Registering};
use nest_rs_schedule::OccurrenceLock;
use sea_orm::DatabaseConnection;

use crate::SeaOrmModule;
use crate::schedule::SeaOrmOccurrenceLock;

/// Claims every occurrence of a `replicas = "one"` job in the app's Postgres.
/// Import it in each app that runs such a job; its replicas then share one
/// table of claims, `nestrs_schedule_claims`
/// ([`ScheduleClaimsMigration`](crate::ScheduleClaimsMigration) creates it,
/// and the boot refuses without it), and each occurrence fires on at most one
/// of them. It claims on the pool [`SeaOrmModule`] opens — the one
/// [`SeaOrmDatabaseModule`](crate::SeaOrmDatabaseModule) runs on — and imports
/// that module.
pub struct SeaOrmScheduleModule;

impl Module for SeaOrmScheduleModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.import::<SeaOrmModule>()
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
            // The pool's budgets must fail a claim before the scheduler stops
            // waiting on it.
            .provide_meta(Net::over::<DatabaseConnection>(
                "the scheduler",
                nest_rs_schedule::LOCK_TIMEOUT,
            ))
            // Declared, so a second lock backend contests it by name (`BACKEND_REMEDY`).
            .provide_declared_factory_after::<Arc<dyn OccurrenceLock>, (DatabaseConnection,), _, _>(
                nest_rs_schedule::BACKEND_REMEDY,
                |container| async move {
                    let db = container.get::<DatabaseConnection>().ok_or_else(|| {
                        anyhow::anyhow!(
                            "SeaOrmScheduleModule: `DatabaseConnection` was not resolved"
                        )
                    })?;
                    let lock = SeaOrmOccurrenceLock::new((*db).clone());
                    lock.prove().await?;
                    Ok(Arc::new(lock) as Arc<dyn OccurrenceLock>)
                },
            )
            .import::<SeaOrmModule>()
    }
}
