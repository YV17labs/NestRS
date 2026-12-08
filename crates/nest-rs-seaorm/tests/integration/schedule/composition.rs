//! `SeaOrmScheduleModule`'s composition, in process: what the boot refuses
//! before any statement is sent.

use std::sync::Arc;

use nest_rs_core::{App, Collecting, ContainerBuilder, LateFactoryError, Module, Registering};
use nest_rs_schedule::{Occurrence, OccurrenceClaim, OccurrenceLock, OccurrenceLockError};
use nest_rs_seaorm::{SeaOrmConfig, SeaOrmScheduleModule};
use sea_orm::DatabaseConnection;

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
