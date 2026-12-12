//! `SeaOrmScheduleModule`'s composition, in process: what the boot refuses
//! before any statement is sent.

use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::{
    App, BudgetPastNetError, Collecting, ContainerBuilder, LateFactoryError, Module, Net,
    Registering, injectable, module,
};
use nest_rs_schedule::{
    LOCK_TIMEOUT, Occurrence, OccurrenceClaim, OccurrenceLock, OccurrenceLockError,
};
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

/// A lazy pool on nothing that listens, waiting `acquire` for a connection and
/// bounding its statements to `statement` when given: were the proof to run,
/// the boot would fail on the dial, never on a budget.
async fn pool(acquire: Duration, statement: Option<Duration>) -> DatabaseConnection {
    let mut options = sea_orm::ConnectOptions::new("postgres://nestrs@127.0.0.1:1/nowhere");
    options.connect_lazy(true).acquire_timeout(acquire);
    if let Some(statement) = statement {
        options.statement_timeout(statement);
    }
    sea_orm::Database::connect(options)
        .await
        .expect("a lazy pool dials nothing")
}

/// The budget refusal a boot of the binding over `pool` answers.
async fn refused(pool: DatabaseConnection) -> BudgetPastNetError {
    let Err(refused) = App::builder()
        .provide(pool)
        .provide(SeaOrmConfig::default())
        .module::<SeaOrmScheduleModule>()
        .build()
        .await
    else {
        panic!("a lock waiting as long as the scheduler must not boot");
    };
    refused
        .downcast::<BudgetPastNetError>()
        .unwrap_or_else(|other| panic!("not a budget refusal: {other:#}"))
}

/// Each budget under the net, their sum at it: the lock waits for both, so
/// the boot refuses naming both settings — before the proof sends anything.
#[tokio::test]
async fn budgets_that_together_reach_the_schedulers_net_fail_the_boot_naming_both_settings() {
    let refused = refused(pool(Duration::from_secs(30), Some(Duration::from_secs(20))).await).await;
    assert_eq!(
        (refused.resource, refused.port, refused.budget, refused.net),
        (
            "the SeaORM occurrence lock",
            "the scheduler",
            LOCK_TIMEOUT,
            LOCK_TIMEOUT
        )
    );
    assert!(refused.setting.starts_with("the sum of "), "{refused}");
    for variable in ["CONNECT_TIMEOUT_SECS", "STATEMENT_TIMEOUT_SECS"] {
        assert!(
            refused
                .setting
                .contains(&nest_rs_config::var_name("seaorm", variable)),
            "{refused}"
        );
    }
}

/// A pool whose statement bound cannot be read is awaited as one holding the
/// default, and held to the net as it is awaited.
#[tokio::test]
async fn a_pool_with_no_statement_bound_is_held_to_the_default_it_is_awaited_for() {
    let refused = refused(pool(Duration::from_secs(40), None).await).await;
    assert_eq!(refused.resource, "the SeaORM occurrence lock");
    assert_eq!(
        refused.budget,
        Duration::from_secs(40) + nest_rs_seaorm::__private::DEFAULT_STATEMENT_TIMEOUT
    );
}

/// A proof the driver fails — here on a connection holding no pool, which
/// sends nothing — refuses the boot as unread: never booting, and never told to
/// run the migration.
#[tokio::test]
async fn a_proof_answered_with_an_error_refuses_the_boot_as_unread() {
    let Err(refused) = App::builder()
        .provide(DatabaseConnection::default())
        .provide(SeaOrmConfig::default())
        .module::<SeaOrmScheduleModule>()
        .build()
        .await
    else {
        panic!("a proof answered with an error must not boot");
    };
    let refused = format!("{refused:#}");
    assert!(
        refused.contains(
            "could not read the schedule's claims table `nestrs_schedule_claims` and its role's \
             privileges"
        ),
        "{refused}"
    );
    assert!(!refused.contains("is missing"), "{refused}");
}

/// A guard's strategy, reaching the pool by injection.
#[injectable]
struct PoolLookup {
    #[inject]
    #[expect(
        dead_code,
        reason = "injected only so the strategy's code reaches the pool"
    )]
    db: Arc<DatabaseConnection>,
}

#[module(providers = [PoolLookup])]
struct GuardedModule;

/// The lock's budget, the pool's two together and 25 s at its defaults, is the
/// scheduler's net's to hold and no other's: a guard's net around a strategy on
/// the pool holds each pool budget alone, so the defaults boot past their
/// budgets with both, and the boot goes on to the proof.
#[tokio::test]
async fn the_locks_budget_is_held_under_the_schedulers_net_and_under_no_guards() {
    let Err(refused) = nest_rs_core::__private::provide_meta(
        App::builder()
            .provide(DatabaseConnection::default())
            .provide(SeaOrmConfig::default()),
        Net::around::<PoolLookup>("the test guard", nest_rs_authn::AUTHENTICATE_TIMEOUT),
    )
    .module::<GuardedModule>()
    .module::<SeaOrmScheduleModule>()
    .build()
    .await
    else {
        panic!("a connection holding no pool proves no claims table");
    };
    assert!(
        refused.downcast_ref::<BudgetPastNetError>().is_none(),
        "{refused:#}"
    );
    assert!(
        format!("{refused:#}").contains("could not read the schedule's claims table"),
        "{refused:#}"
    );
}
