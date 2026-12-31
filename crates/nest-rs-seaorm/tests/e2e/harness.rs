//! The suite's Postgres, over TLS alone at `<PREFIX>_SEAORM__URL`, opened with
//! the pool's own options so it verifies the certificate as the app does.

use std::marker::PhantomData;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use nest_rs_authz::__private::install_ability;
use nest_rs_authz::{Ability, AbilityBuilder};
use nest_rs_database::__private::with_request_executor;
use nest_rs_seaorm::__private::SeaOrmExecutor;
use nest_rs_seaorm::SeaOrmConfig;
use nest_rs_testing::EphemeralDatabase;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbErr};
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};

pub(crate) fn url() -> String {
    nest_rs_config::ConfigService::for_namespace("seaorm")
        .get("URL")
        .expect("a readable database URL")
        .expect("the dev container and CI name the suite's Postgres")
}

pub(crate) fn options(url: String) -> sea_orm::ConnectOptions {
    SeaOrmConfig {
        url: url.into(),
        ..SeaOrmConfig::default()
    }
    .connect_options()
    .expect("the suite's Postgres URL verifies TLS")
}

pub(crate) async fn connect() -> DatabaseConnection {
    Database::connect(options(url()))
        .await
        .unwrap_or_else(|err| panic!("connect to the suite's Postgres: {err}"))
}

pub(crate) fn granting(grants: impl FnOnce(&mut AbilityBuilder)) -> Ability {
    let mut b = AbilityBuilder::new();
    grants(&mut b);
    b.build().expect("valid test ability")
}

/// `work`, in a request unit on the pool under `ability`.
pub(crate) async fn under<T>(
    conn: &DatabaseConnection,
    ability: impl Into<Arc<Ability>>,
    work: impl Future<Output = T>,
) -> T {
    let pool = SeaOrmExecutor::Pool(conn.clone()).into();
    with_request_executor(pool, install_ability(ability.into(), work)).await
}

pub(crate) async fn connect_arc() -> Arc<DatabaseConnection> {
    Arc::new(connect().await)
}

/// A database of its own with no table in it.
pub(crate) struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

/// The tables an app's boot reads, there before it.
pub(crate) trait ProbeTables: Send + Sync + 'static {
    fn ddl() -> String;
}

/// A database of its own holding `T`'s tables and nothing else.
pub(crate) struct ProbeMigrator<T>(PhantomData<T>);

impl<T: ProbeTables> MigratorTrait for ProbeMigrator<T> {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(Self(PhantomData))]
    }
}

impl<T> MigrationName for ProbeMigrator<T> {
    fn name(&self) -> &str {
        "m00000000_000000_probe_tables"
    }
}

#[async_trait]
impl<T: ProbeTables> MigrationTrait for ProbeMigrator<T> {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(&T::ddl())
            .await
            .map(drop)
    }
}

/// Run the one-time DDL (+ seed) for a probe table shared by several tests.
///
/// nextest gives each test its own process, and `CREATE TABLE IF NOT EXISTS`
/// races the Postgres catalog between them: the DDL runs under an advisory lock
/// keyed on `table`. `sql` must be `;`-terminated and safe to re-run.
pub(crate) async fn setup_shared_table(conn: &DatabaseConnection, table: &str, sql: &str) {
    let lock_key = advisory_lock_key(table);
    conn.execute_unprepared(&format!(
        "BEGIN; SELECT pg_advisory_xact_lock({lock_key}); {sql} COMMIT;"
    ))
    .await
    .unwrap_or_else(|err| panic!("set up the shared probe table `{table}`: {err}"));
}

/// The text of the one `` ```sql title="{title}" `` block of `page`, a path under
/// the docs' pages: a procedure an operator runs, as printed.
pub(crate) fn documented_sql(page: &str, title: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/src/content/docs")
        .join(page);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("the page {} reads: {error}", path.display()));
    let fence = format!("```sql title=\"{title}\"\n");
    let mut blocks = text.split(&fence).skip(1);
    let (Some(block), None) = (blocks.next(), blocks.next()) else {
        panic!("{page} holds one block titled `{title}`");
    };
    let (sql, _) = block.split_once("```").expect("the block closes");
    sql.trim().to_owned()
}

/// The password every role a test creates is given — a fixture, never a
/// secret.
pub(crate) const ROLE_PASSWORD: &str = "nestrs-e2e-role";

/// A login role of the test's own on its database, holding only what a test
/// grants it; dropped with what it was granted when the test ends.
pub(crate) struct ConfinedRole {
    pub(crate) name: String,
    database_url: String,
    /// The search path its connections open with, as a startup option sets
    /// it: verbatim, where `SET` would quote or lowercase it.
    pub(crate) search_path: Option<&'static str>,
}

impl ConfinedRole {
    pub(crate) async fn create(database: &EphemeralDatabase) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        let name = format!("nestrs_e2e_role_{}_{nanos}", std::process::id());
        database
            .connection()
            .execute_unprepared(&format!(
                "CREATE ROLE \"{name}\" LOGIN PASSWORD '{ROLE_PASSWORD}'"
            ))
            .await
            .expect("create the role");
        Self {
            name,
            database_url: database.url().to_owned(),
            search_path: None,
        }
    }

    /// This role, its connections opening with `path` as their search path.
    pub(crate) fn searching(mut self, path: &'static str) -> Self {
        self.search_path = Some(path);
        self
    }

    /// Run `statement` on `db`, its `<role>` naming this role.
    pub(crate) async fn granted(&self, db: &DatabaseConnection, statement: &str) {
        db.execute_unprepared(&statement.replace("<role>", &format!("\"{}\"", self.name)))
            .await
            .expect("grant the role");
    }

    /// The test's database, as this role.
    pub(crate) fn url(&self) -> String {
        let url = nest_rs_testing::url_as(&self.database_url, &self.name, ROLE_PASSWORD);
        let Some(path) = self.search_path else {
            return url;
        };
        let separator = if url.contains('?') { '&' } else { '?' };
        format!("{url}{separator}options=-c%20search_path%3D{path}")
    }

    /// The pool's configuration, connecting as this role.
    pub(crate) fn config(&self) -> SeaOrmConfig {
        SeaOrmConfig {
            url: self.url().into(),
            ..SeaOrmConfig::default()
        }
    }
}

impl Drop for ConfinedRole {
    fn drop(&mut self) {
        // A runtime on its own thread, as `EphemeralDatabase`'s drop, so
        // teardown works whatever the test runtime's flavour.
        let (name, url) = (
            std::mem::take(&mut self.name),
            std::mem::take(&mut self.database_url),
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "teardown is best-effort: a role left behind holds nothing once its database is dropped"
        )]
        let _ = std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(async move {
                if let Ok(admin) = sea_orm::Database::connect(options(url)).await {
                    let _ = admin
                        .execute_unprepared(&format!("DROP OWNED BY \"{name}\""))
                        .await;
                    let _ = admin
                        .execute_unprepared(&format!("DROP ROLE IF EXISTS \"{name}\""))
                        .await;
                }
            });
        })
        .join();
    }
}

/// The two tables a commit-time failure is provoked with: a child whose foreign
/// key is `DEFERRABLE INITIALLY DEFERRED`, so the `COMMIT` is what refuses an
/// orphan. Returns the child table's name.
pub(crate) async fn deferred_probe_tables(conn: &DatabaseConnection, prefix: &str) -> String {
    let parents = format!("{prefix}_parents");
    let children = format!("{prefix}_children");
    setup_shared_table(
        conn,
        &children,
        &format!(
            "CREATE TABLE IF NOT EXISTS {parents} (id INT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS {children} (
                 id INT PRIMARY KEY,
                 parent_id INT NOT NULL REFERENCES {parents}(id)
                     DEFERRABLE INITIALLY DEFERRED
             );"
        ),
    )
    .await;
    children
}

/// FNV-1a over `name`: the lock must agree across nextest processes, which
/// `DefaultHasher`'s per-process seed breaks.
pub(crate) fn advisory_lock_key(name: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    hash as i64
}

/// A pool of exactly one connection with a short acquire timeout; the caller
/// holds it (`TransactionTrait::begin`) so every other acquire fails.
pub(crate) async fn starved_pool() -> DatabaseConnection {
    let mut options = options(url());
    options
        .max_connections(1)
        .min_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_lazy(true)
        .acquire_timeout(std::time::Duration::from_millis(250));
    let pool = sea_orm::Database::connect(options)
        .await
        .expect("a one-connection pool is built");
    // sqlx counts opening a connection against the acquire timeout; a lazy pool
    // opens its minimum in the background, under sqlx's own deadline.
    nest_rs_testing::wait_until(std::time::Duration::from_secs(10), || {
        pool.get_postgres_connection_pool().num_idle() == 1
    })
    .await;
    pool
}

/// How many statements on `db`'s database wait for a lock another holds.
pub(crate) async fn waiting_on_a_lock(db: &DatabaseConnection) -> i64 {
    db.query_one_raw(sea_orm::Statement::from_string(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT count(*) AS waiting FROM pg_stat_activity \
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
    ))
    .await
    .expect("the server's activity is read")
    .expect("a row")
    .try_get("", "waiting")
    .expect("a count")
}

/// The backend pid serving `executor`, so a probe can have the server close that
/// exact session out from under it.
pub(crate) async fn backend_pid(executor: &impl ConnectionTrait) -> i32 {
    executor
        .query_one_raw(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT pg_backend_pid()",
        ))
        .await
        .expect("read this session's backend pid")
        .expect("one row")
        .try_get_by_index(0)
        .expect("an i32 pid")
}

/// Terminate `pid` from another connection — `57P01` on whatever that session
/// was doing.
pub(crate) async fn terminate_backend(killer: &DatabaseConnection, pid: i32) {
    killer
        .execute_unprepared(&format!("SELECT pg_terminate_backend({pid})"))
        .await
        .expect("terminate the probe's backend");
}

/// Cancel the statement `pid` runs from another connection: `57014` on it.
pub(crate) async fn cancel_backend(canceller: &DatabaseConnection, pid: i32) {
    canceller
        .execute_unprepared(&format!("SELECT pg_cancel_backend({pid})"))
        .await
        .expect("cancel the probe's statement");
}

/// Waits for `pid` to run a `pg_sleep`, read from another connection.
pub(crate) async fn asleep(observer: &DatabaseConnection, pid: i32) {
    let sleeping = sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "SELECT pid FROM pg_stat_activity WHERE pid = $1 AND wait_event = 'PgSleep'",
        [pid.into()],
    );
    nest_rs_testing::wait_for(std::time::Duration::from_secs(60), || async {
        let read = observer.query_one_raw(sleeping.clone()).await;
        read.expect("pg_stat_activity answers").is_some()
    })
    .await;
}

/// What a piece of after-commit work saw when it ran.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Sighting {
    /// The probe table's rows, counted on a connection **outside** the
    /// boundary — so only what had committed.
    pub(crate) committed: i64,
    /// Whether the work's own ambient executor was the pool, outside the
    /// transaction it waited for.
    pub(crate) on_pool: bool,
}

/// Where the probe's work records what it saw — empty while it has not run.
pub(crate) type Sightings = Arc<std::sync::Mutex<Vec<Sighting>>>;

/// A fresh one-column table for one test, so a row count is that test's alone;
/// its key fills itself when a row names none.
pub(crate) async fn fresh_table(conn: &DatabaseConnection, table: &str) {
    for sql in [
        format!("DROP TABLE IF EXISTS {table}"),
        format!("CREATE TABLE {table} (id serial PRIMARY KEY)"),
    ] {
        conn.execute_unprepared(&sql)
            .await
            .unwrap_or_else(|err| panic!("set up the probe table `{table}`: {err}"));
    }
}

/// `table`'s rows, as `conn` sees them: the pool's committed rows, or a
/// listener's executor's own.
pub(crate) async fn committed_rows(conn: &impl ConnectionTrait, table: &str) -> i64 {
    conn.query_one_raw(sea_orm::Statement::from_string(
        conn.get_database_backend(),
        format!("SELECT count(*)::bigint AS n FROM {table}"),
    ))
    .await
    .expect("the count runs")
    .expect("a count returns a row")
    .try_get::<i64>("", "n")
    .expect("the count is an integer")
}

/// Run from inside a boundary's body: write one row on the ambient executor,
/// then hand the boundary work for after its commit that records what it sees.
///
/// The work counts on `observer`, outside the boundary: the boundary's own
/// executor would see its uncommitted row and pass either way.
pub(crate) async fn write_and_hold(
    table: &'static str,
    observer: Arc<DatabaseConnection>,
    sightings: Sightings,
) {
    nest_rs_seaorm::__private::current_executor()
        .expect("the body runs with an ambient executor")
        .execute_unprepared(&format!("INSERT INTO {table} (id) VALUES (1)"))
        .await
        .expect("the write lands in the boundary's transaction");
    nest_rs_database::after_commit(async move {
        let committed = committed_rows(&*observer, table).await;
        let on_pool = matches!(
            nest_rs_seaorm::__private::current_executor(),
            Some(nest_rs_seaorm::__private::SeaOrmExecutor::Pool(_))
        );
        sightings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(Sighting { committed, on_pool });
    })
    .await;
}

/// What the probe's work recorded.
pub(crate) fn sighted(sightings: &Sightings) -> Vec<Sighting> {
    std::mem::take(
        &mut *sightings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

/// What the probe route answers, built per request.
type Probed = std::pin::Pin<
    Box<dyn std::future::Future<Output = nest_rs_http::Result<nest_rs_http::Response>> + Send>,
>;

/// What the probe route runs as its handler, seeded per test: the HTTP edge
/// runs it as one request, inside the unit of work the binding opens.
pub(crate) struct ProbeHandler(Box<dyn Fn() -> Probed + Send + Sync>);

impl ProbeHandler {
    pub(crate) fn new<F, Fut>(handler: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = nest_rs_http::Result<nest_rs_http::Response>>
            + Send
            + 'static,
    {
        Self(Box::new(move || Box::pin(handler())))
    }

    /// A handler answering `status` once `work` ran.
    pub(crate) fn answering<F, Fut>(status: nest_rs_http::StatusCode, work: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let work = Arc::new(work);
        Self::new(move || {
            let work = Arc::clone(&work);
            async move {
                work().await;
                Ok(answered(status))
            }
        })
    }
}

/// The one route a probe app serves: `POST /probe`, answering what its seeded
/// [`ProbeHandler`] answers.
#[nest_rs_http::controller(path = "/probe")]
pub(crate) struct ProbeController {
    #[inject]
    handler: Arc<ProbeHandler>,
}

#[nest_rs_http::routes]
impl ProbeController {
    #[post("/")]
    #[public]
    async fn run(&self) -> nest_rs_http::Result<nest_rs_http::Response> {
        (self.handler.0)().await
    }
}

/// The probe route over the suite's Postgres, through the binding.
#[nest_rs_core::module(
    imports = [
        nest_rs_seaorm::SeaOrmModule::for_root(SeaOrmConfig {
            url: url().into(),
            ..Default::default()
        }),
        nest_rs_seaorm::SeaOrmDatabaseModule,
    ],
    providers = [ProbeController],
)]
pub(crate) struct ProbeModule;

/// A probe app of `M` whose route runs `handler`.
pub(crate) async fn probe_app<M: nest_rs_core::Module + 'static>(
    handler: ProbeHandler,
) -> nest_rs_testing::TestApp {
    nest_rs_testing::TestApp::builder()
        .provide(handler)
        .module::<M>()
        .build()
        .await
        .expect("the probe app boots against live Postgres")
}

/// The status `POST /probe` answers on `app`.
pub(crate) async fn probe(app: &nest_rs_testing::TestApp) -> nest_rs_http::StatusCode {
    app.http().post("/probe").send().await.0.status()
}

/// A response of `status` alone.
pub(crate) fn answered(status: nest_rs_http::StatusCode) -> nest_rs_http::Response {
    nest_rs_http::Response::builder().status(status).finish()
}
