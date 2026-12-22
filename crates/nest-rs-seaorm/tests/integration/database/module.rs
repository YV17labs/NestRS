//! Covers `src/database/module.rs` under the HTTP edge, which runs each request
//! as a unit of the binding: the request deadline the edge sets cuts the
//! handler alone, so a commit outliving the deadline answers the handler's own
//! status, and a request carrying units of its own runs on the pool.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::{Layer, UnitContext, async_trait, injectable, module};
use nest_rs_database::{Executor, OpenUnit, Settlement, UnhonouredError, UnitOfWork, UnitSpec};
use nest_rs_guards::{Denial, GlobalGuards, Guard};
use nest_rs_http::StatusCode;
use nest_rs_http::{HttpConfig, HttpModule, controller, routes};
use nest_rs_seaorm::{SeaOrmConfig, SeaOrmDatabaseModule, SeaOrmModule};
use nest_rs_testing::TestApp;
use sea_orm::DatabaseConnection;
use tokio::time::Instant;

/// A binding whose commit takes two seconds, on a task of its own.
struct SlowCommit;

struct SlowCommitUnit;

/// The handle a stub unit installs, reaching no database: a pool, and the
/// block a mutation root field opens on it, which settles nothing.
struct Nowhere;

impl Executor for Nowhere {
    fn holds(&self) -> nest_rs_database::Holds<'_> {
        nest_rs_database::Holds::Pool(self)
    }
}

impl nest_rs_database::HeldPool for Nowhere {
    fn transaction(&self) -> Arc<dyn nest_rs_database::AtomicBlock> {
        Arc::new(NowhereBlock)
    }

    fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
        None
    }
}

struct NowhereBlock;

impl Executor for NowhereBlock {
    fn holds(&self) -> nest_rs_database::Holds<'_> {
        nest_rs_database::Holds::Transaction(self)
    }
}

impl nest_rs_database::HeldTransaction for NowhereBlock {
    fn after_commit(&self, _work: nest_rs_database::Deferred) {
        unreachable!("no test holds work on this block")
    }

    fn savepoint(&self) -> Arc<dyn nest_rs_database::AtomicBlock> {
        Arc::new(Self)
    }

    fn outbox(&self) -> Option<&dyn nest_rs_database::Outbox> {
        None
    }
}

impl nest_rs_database::AtomicBlock for NowhereBlock {
    fn settle(
        self: Arc<Self>,
        _ok: bool,
    ) -> Pin<Box<dyn Future<Output = Result<(), nest_rs_database::AtomicError>> + Send>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

impl UnitOfWork for SlowCommit {
    fn open(&self, _: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        Ok(Box::new(SlowCommitUnit))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

impl OpenUnit for SlowCommitUnit {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::new(Nowhere)
    }

    fn settle(self: Box<Self>, _ok: bool) -> Pin<Box<dyn Future<Output = Settlement> + Send>> {
        let committed = tokio::spawn(tokio::time::sleep(Duration::from_secs(2)));
        Box::pin(async move {
            drop(committed.await);
            Settlement::Settled
        })
    }
}

#[controller(path = "/probe")]
struct ProbeController;

#[routes]
impl ProbeController {
    #[post("/quick")]
    #[public]
    async fn quick(&self) -> StatusCode {
        tokio::time::sleep(Duration::from_millis(500)).await;
        StatusCode::CREATED
    }

    #[post("/slow")]
    #[public]
    async fn slow(&self) -> StatusCode {
        tokio::time::sleep(Duration::from_secs(30)).await;
        StatusCode::CREATED
    }
}

#[module(
    imports = [
        HttpModule::for_root(HttpConfig {
            request_timeout: Some(Duration::from_secs(1)),
            ..HttpConfig::default()
        }),
        SeaOrmDatabaseModule,
    ],
    providers = [ProbeController],
)]
struct ProbeModule;

async fn boot() -> TestApp {
    TestApp::builder()
        .provide(DatabaseConnection::default())
        .provide(SeaOrmConfig::default())
        .provide_dyn::<dyn UnitOfWork>(Arc::new(SlowCommit))
        .module::<ProbeModule>()
        .build()
        .await
        .expect("the binding boots over a seeded pool and unit of work")
}

#[tokio::test(start_paused = true)]
async fn a_post_whose_commit_outlives_the_request_timeout_answers_its_own_status() {
    let app = boot().await;
    let started = Instant::now();
    let resp = app.http().post("/probe/quick").send().await;
    resp.assert_status(StatusCode::CREATED);
    assert_eq!(
        started.elapsed(),
        Duration::from_millis(2500),
        "the commit was waited for past the deadline, never cut"
    );
}

#[tokio::test(start_paused = true)]
async fn a_handler_past_the_request_timeout_is_cut_and_answered_503() {
    let app = boot().await;
    let started = Instant::now();
    let resp = app.http().post("/probe/slow").send().await;
    resp.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    resp.assert_header(nest_rs_http::header::RETRY_AFTER, "1");
    assert_eq!(started.elapsed(), Duration::from_secs(1));
}

/// A binding that journals the unit and policy of every unit it opens.
#[derive(Default)]
struct Journaling(std::sync::Mutex<Vec<String>>);

impl Journaling {
    fn read(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl UnitOfWork for Journaling {
    fn open(&self, spec: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        let policy = match spec.policy {
            nest_rs_database::TransactionPolicy::PerUnit => "per_unit",
            _ => "pool",
        };
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(format!("{} {policy}", spec.unit.name()));
        Ok(Box::new(Journaled))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

/// A unit [`Journaling`] opened, settling nothing.
struct Journaled;

impl OpenUnit for Journaled {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::new(Nowhere)
    }

    fn settle(self: Box<Self>, _ok: bool) -> Pin<Box<dyn Future<Output = Settlement> + Send>> {
        Box::pin(std::future::ready(Settlement::Settled))
    }
}

#[nest_rs_graphql::resolver]
struct WritesResolver;

#[nest_rs_graphql::operations]
impl WritesResolver {
    #[query]
    #[public]
    async fn read(&self) -> bool {
        true
    }

    #[mutation]
    #[public]
    async fn write(&self) -> bool {
        true
    }
}

#[module(
    imports = [
        HttpModule,
        SeaOrmDatabaseModule,
        nest_rs_graphql::GraphqlModule,
    ],
    providers = [WritesResolver, ProbeController],
)]
struct GraphqlProbeModule;

/// `/graphql` runs on the pool whatever its method, and each operation opens
/// its own unit: one boundary decides, never the request's transaction.
#[tokio::test(start_paused = true)]
async fn a_graphql_request_runs_on_the_pool_and_each_operation_opens_its_own_unit() {
    let journal = Arc::new(Journaling::default());
    let app = TestApp::builder()
        .provide(DatabaseConnection::default())
        .provide(SeaOrmConfig::default())
        .provide_dyn::<dyn UnitOfWork>(Arc::clone(&journal) as Arc<dyn UnitOfWork>)
        .module::<GraphqlProbeModule>()
        .build()
        .await
        .expect("the binding boots over a seeded pool and unit of work");

    for (query, field) in [("{ read }", "read"), ("mutation { write }", "write")] {
        let answered = app
            .http()
            .post("/graphql")
            .body_json(&serde_json::json!({ "query": query }))
            .send()
            .await;
        answered.assert_status_is_ok();
        answered
            .assert_json(serde_json::json!({ "data": { field: true } }))
            .await;
    }
    app.http()
        .post("/probe/quick")
        .send()
        .await
        .assert_status(StatusCode::CREATED);

    assert_eq!(
        journal.read(),
        [
            "http.request pool",
            "graphql.operation pool",
            "http.request pool",
            "graphql.operation per_unit",
            "http.request per_unit",
        ]
    );
}

mod memo {
    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Memo", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "memos")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose(input(create, update))]
        pub body: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[nest_rs_core::injectable]
#[derive(Default)]
struct MemosService;

impl nest_rs_seaorm::CrudService for MemosService {
    type Entity = memo::Entity;
}

impl nest_rs_seaorm::Creatable for MemosService {
    type Create = memo::CreateMemo;
}

impl nest_rs_seaorm::Updatable for MemosService {
    type Update = memo::UpdateMemo;
}

impl nest_rs_seaorm::Deletable for MemosService {}

#[controller(path = "/memos")]
struct MemosController {
    #[inject]
    svc: Arc<MemosService>,
}

#[nest_rs_http::crud(service = MemosService)]
impl MemosController {}

#[module(providers = [MemosService])]
struct MemosModule;

#[module(imports = [MemosModule], providers = [MemosController])]
struct MemosHttpModule;

#[nest_rs_graphql::resolver]
struct MemosResolver {
    #[inject]
    svc: Arc<MemosService>,
}

#[nest_rs_graphql::crud(service = MemosService)]
impl MemosResolver {}

#[module(imports = [MemosModule], providers = [MemosResolver])]
struct MemosGraphqlModule;

/// The unmet dependency `module`'s boot fails with, when it fails with one.
async fn unmet_dependency<M: nest_rs_core::Module>() -> nest_rs_core::MissingDependencyError {
    let Err(refused) = nest_rs_core::App::builder().module::<M>().build().await else {
        panic!("no unit-of-work binding is imported");
    };
    refused
        .downcast::<nest_rs_core::MissingDependencyError>()
        .unwrap_or_else(|refused| panic!("not the unmet dependency: {refused:#}"))
}

#[tokio::test]
async fn a_crud_host_with_no_unit_of_work_binding_is_refused_at_boot_naming_it() {
    for (missing, host) in [
        (
            unmet_dependency::<MemosHttpModule>().await,
            "MemosController",
        ),
        (
            unmet_dependency::<MemosGraphqlModule>().await,
            "MemosResolver",
        ),
    ] {
        assert_eq!(
            (
                missing.consumer,
                missing.dependency,
                missing.remedy.as_deref()
            ),
            (
                host,
                "dyn UnitOfWork",
                Some(nest_rs_database::BACKEND_REMEDY)
            ),
        );
        assert!(
            missing
                .to_string()
                .contains("`nest_rs::seaorm::SeaOrmDatabaseModule`"),
            "{missing}"
        );
    }
}

/// Answers for the ability the `#[crud]` gates read, which this boot never serves.
#[injectable]
#[derive(Default, Layer)]
struct MemosAuthzGuard;

#[async_trait]
impl Guard for MemosAuthzGuard {
    fn __attaches_ability(&self) -> bool {
        true
    }

    async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

#[module(
    imports = [MemosHttpModule, MemosGraphqlModule, SeaOrmDatabaseModule],
    providers = [GlobalGuards<(MemosAuthzGuard,)>],
)]
struct BoundMemosModule;

#[tokio::test]
async fn a_crud_host_boots_beside_the_binding() {
    nest_rs_core::App::builder()
        .provide(DatabaseConnection::default())
        .provide(SeaOrmConfig::default())
        .module::<BoundMemosModule>()
        .build()
        .await
        .expect("the binding meets every host's unit of work");
}

mod sheet {
    use nest_rs_seaorm::expose;
    use sea_orm::entity::prelude::*;

    #[expose(name = "Sheet", graphql, service = super::SheetsService)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "sheets")]
    pub(super) struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub(super) enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

/// The service an exposed entity names: its loader runs `Repo`.
#[nest_rs_core::injectable]
#[derive(Default)]
struct SheetsService;

impl nest_rs_seaorm::CrudService for SheetsService {
    type Entity = sheet::Entity;
}

#[module(providers = [SheetsService])]
struct SheetsModule;

#[tokio::test]
async fn the_service_an_exposed_entity_names_is_refused_with_no_binding() {
    let missing = unmet_dependency::<SheetsModule>().await;
    assert_eq!(
        (
            missing.consumer,
            missing.dependency,
            missing.remedy.as_deref()
        ),
        (
            "SheetsService",
            "dyn UnitOfWork",
            Some(nest_rs_database::BACKEND_REMEDY)
        ),
    );
}

/// A provider reaching the pool by injection alone: no unit of work runs it.
#[expect(
    dead_code,
    reason = "the pool is declared for the container to resolve, never read"
)]
#[nest_rs_core::injectable]
struct ReadsThePool {
    #[inject]
    db: Arc<DatabaseConnection>,
}

#[module(providers = [ReadsThePool])]
struct PoolOnlyModule;

#[tokio::test]
async fn a_pool_reached_only_by_injection_boots_with_no_binding_and_says_nothing() {
    let logs = nest_rs_testing::LogCapture::install();
    nest_rs_core::App::builder()
        .provide(DatabaseConnection::default())
        .module::<PoolOnlyModule>()
        .build()
        .await
        .expect("a strategy that injects the pool needs no unit of work");
    let said: Vec<_> = [tracing::Level::WARN, tracing::Level::ERROR]
        .into_iter()
        .flat_map(|level| logs.events_at(level))
        .collect();
    assert!(said.is_empty(), "correct wiring says nothing: {said:?}");
}

/// The binding alone, naming nothing it runs on.
#[module(imports = [SeaOrmDatabaseModule])]
struct BindingAlone;

#[tokio::test]
async fn the_binding_alone_opens_the_pool_it_runs_on() {
    let Err(refused) = nest_rs_core::App::builder()
        .provide(SeaOrmConfig::default())
        .module::<BindingAlone>()
        .build()
        .await
    else {
        panic!("a config naming no database opens no pool");
    };
    let said = format!("{refused:#}");
    assert!(
        said.contains(&nest_rs_config::var_name("seaorm", "URL")),
        "the pool's own refusal, naming its variable: {said}"
    );
}

#[tokio::test]
async fn the_binding_alone_reads_the_config_of_a_pool_the_app_was_handed() {
    let app = nest_rs_core::App::builder()
        .provide(DatabaseConnection::default())
        .module::<BindingAlone>()
        .build()
        .await
        .unwrap_or_else(|refused| panic!("the binding reads the pool's config: {refused:#}"));
    assert!(app.container().get::<SeaOrmConfig>().is_some());
}

/// A pool budget no default holds, so only the pin can have set it.
const PINNED_CONNECTIONS: u32 = 7;

fn pinned_pool() -> SeaOrmConfig {
    SeaOrmConfig {
        max_connections: PINNED_CONNECTIONS,
        ..SeaOrmConfig::default()
    }
}

#[module(imports = [SeaOrmDatabaseModule, SeaOrmModule::for_root(pinned_pool())])]
struct BindingThenPin;

#[module(imports = [SeaOrmModule::for_root(pinned_pool()), SeaOrmDatabaseModule])]
struct PinThenBinding;

async fn pool_connections<M: nest_rs_core::Module>() -> u32 {
    nest_rs_core::App::builder()
        .provide(DatabaseConnection::default())
        .module::<M>()
        .build()
        .await
        .unwrap_or_else(|refused| panic!("the pin beside the binding boots: {refused:#}"))
        .container()
        .get::<SeaOrmConfig>()
        .expect("the pool's config")
        .max_connections
}

#[tokio::test]
async fn a_pin_at_the_root_supersedes_the_binding_s_bare_import_in_either_order() {
    assert_ne!(SeaOrmConfig::default().max_connections, PINNED_CONNECTIONS);
    assert_eq!(
        pool_connections::<BindingThenPin>().await,
        PINNED_CONNECTIONS
    );
    assert_eq!(
        pool_connections::<PinThenBinding>().await,
        PINNED_CONNECTIONS
    );
}
