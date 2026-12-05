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

#[cfg(test)]
mod tests {
    use nest_rs_core::{App, LateFactoryError};
    use nest_rs_schedule::{Occurrence, OccurrenceClaim, OccurrenceLockError};

    use super::*;
    use crate::SeaOrmConfig;

    /// Another backend's lock — what a second occurrence-lock binding would
    /// declare.
    struct ElsewhereLock;

    #[async_trait::async_trait]
    impl OccurrenceLock for ElsewhereLock {
        async fn claim(&self, _: &Occurrence) -> Result<OccurrenceClaim, OccurrenceLockError> {
            Ok(OccurrenceClaim::Claimed)
        }

        async fn claimed(&self, _: &str) -> Result<bool, OccurrenceLockError> {
            Ok(false)
        }
    }

    struct ElsewhereScheduleModule;

    impl Module for ElsewhereScheduleModule {
        fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
            builder
        }

        fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
            builder.provide_declared_factory::<Arc<dyn OccurrenceLock>, _, _>(
                nest_rs_schedule::BACKEND_REMEDY,
                |_| async { Ok(Arc::new(ElsewhereLock) as Arc<dyn OccurrenceLock>) },
            )
        }
    }

    /// Two lock bindings fail the boot before any factory runs, so before
    /// Postgres is reached, naming the port's remedy — whichever comes first.
    #[tokio::test]
    async fn a_second_occurrence_lock_beside_postgres_fails_the_boot_naming_the_remedy() {
        for seaorm_first in [true, false] {
            let app = App::builder()
                .provide(DatabaseConnection::default())
                .provide(SeaOrmConfig::default());
            let app = if seaorm_first {
                app.module::<SeaOrmScheduleModule>()
                    .module::<ElsewhereScheduleModule>()
            } else {
                app.module::<ElsewhereScheduleModule>()
                    .module::<SeaOrmScheduleModule>()
            };
            let Err(refused) = app.build().await else {
                panic!("two occurrence-lock backends must not boot");
            };
            let rendered = format!("{refused:#}");
            assert!(
                rendered.contains(nest_rs_schedule::BACKEND_REMEDY),
                "seaorm first: {seaorm_first}: {rendered}"
            );
        }
    }

    /// The port's remedy names this binding beside Redis's.
    #[test]
    fn the_ports_remedy_names_this_binding() {
        assert!(
            nest_rs_schedule::BACKEND_REMEDY.contains("`nest_rs::seaorm::SeaOrmScheduleModule`"),
            "{}",
            nest_rs_schedule::BACKEND_REMEDY
        );
    }

    /// A hand-written importer that imports the binding in its register alone.
    struct RegistersOnly;

    impl Module for RegistersOnly {
        fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
            builder.import::<SeaOrmScheduleModule>()
        }
    }

    #[tokio::test]
    async fn the_binding_registered_without_its_collect_fails_the_boot_naming_its_lock() {
        let Err(refused) = App::builder()
            .provide(DatabaseConnection::default())
            .provide(SeaOrmConfig::default())
            .module::<RegistersOnly>()
            .build()
            .await
        else {
            panic!("every job firing once would find no lock, in silence");
        };
        let late = refused
            .downcast_ref::<LateFactoryError>()
            .unwrap_or_else(|| panic!("not the late-factory refusal: {refused:#}"));
        assert_eq!(
            late.type_name,
            std::any::type_name::<Arc<dyn OccurrenceLock>>()
        );
    }
}
