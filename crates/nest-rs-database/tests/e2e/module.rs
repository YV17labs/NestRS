//! Covers `src/module.rs`: an app runs on SeaORM's binding with the pool opened
//! beside it, on one database, and closing the app says goodbye on it.

use std::time::Duration;

use nest_rs_core::operation_log::{Kind, Unit};
use nest_rs_core::{App, module};
use nest_rs_database::__private::{DatabaseConfig, DatabaseModule, DatabasePool};
use nest_rs_database::{ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec, run_unit};
use nest_rs_seaorm::__private::current_executor;
use nest_rs_seaorm::{SeaOrmConfig, SeaOrmDatabaseModule};
use sea_orm::ConnectionTrait as _;

use crate::harness::{asked, count, notes};

const UNIT: Unit =
    nest_rs_core::__private::declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message");

/// Away from this suite's entities: an app is held to those below its modules' folders.
mod both {
    use super::*;

    #[module(imports = [DatabaseModule, SeaOrmDatabaseModule])]
    pub(super) struct BothModule;
}

#[tokio::test]
async fn an_app_runs_both_pools_on_one_database_and_closes_both() {
    const OPEN: &str = "(SELECT count(*) FROM pg_stat_activity \
                         WHERE datname = current_database() AND application_name = 'nestrs')";
    const CUT: &str = "(SELECT sessions_abandoned FROM pg_stat_database \
                        WHERE datname = current_database())";
    let database = notes().await;
    let app = App::builder()
        .provide(SeaOrmConfig {
            url: database.url().into(),
            ..SeaOrmConfig::default()
        })
        .provide(DatabaseConfig {
            url: database.url().into(),
            ..DatabaseConfig::default()
        })
        .module::<both::BothModule>()
        .build()
        .await
        .expect("both answer");
    let unit_of_work = app.container().get_dyn::<dyn UnitOfWork>();
    let pool = app.container().get::<DatabasePool>().expect("the pool");
    let mut lease = pool.lease().await.expect("a connection");

    run_unit(
        unit_of_work.as_ref(),
        UnitSpec::new(UNIT, ExecutorScope::Job, TransactionPolicy::PerUnit),
        async {
            current_executor()
                .expect("SeaORM's binding runs the unit")
                .execute_unprepared("INSERT INTO notes VALUES (1)")
                .await
                .expect("the write");
            assert_eq!(count(&mut lease).await, 0, "it is not committed");
            Ok(())
        },
        Result::is_ok,
        Err,
    )
    .await
    .expect("the unit commits");
    assert_eq!(count(&mut lease).await, 1);
    drop(lease);
    assert_eq!(asked(&database, OPEN).await, 1);

    app.close().await;
    // The server ends a session when it next schedules it: a guard, never a pace.
    nest_rs_testing::wait_for(Duration::from_secs(30), || async {
        asked(&database, OPEN).await == 0
    })
    .await;
    assert_eq!(asked(&database, CUT).await, 0, "each said goodbye");
}
