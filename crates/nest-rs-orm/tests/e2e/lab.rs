//! [`Lab`] — a database of a test's own, what it holds, and what this suite alone asks
//! of a run.

use std::time::Duration;

use nest_rs_config::Environment;
use nest_rs_core::EnvPrefix;
use nest_rs_database::__private::{DatabaseConfig, DirectDialer};
use nest_rs_orm::__private::Waits;
use nest_rs_testing::{EphemeralDatabase, url_as, wait_for};
use sea_orm_migration::{MigrationTrait, MigratorTrait};
use sqlx::postgres::{PgConnectOptions, PgConnection, PgRow};
use sqlx::{AssertSqlSafe, Executor as _, FromRow};

use crate::child::{Folder, Migrate, WAITS};

struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

pub(crate) struct Lab {
    database: EphemeralDatabase,
    session: PgConnection,
}

/// All a database holds but the record: its schemas, its extensions, the objects of each
/// schema, their columns, their indexes and their constraints.
const SCHEMA: &str = "\
WITH app AS (
    SELECT oid, nspname FROM pg_namespace
    WHERE nspname NOT LIKE 'pg\\_%' AND nspname <> 'information_schema'
), rel AS (
    SELECT c.* FROM pg_class c JOIN app ON app.oid = c.relnamespace
    WHERE c.relname NOT LIKE 'nestrs\\_migrations%'
)
SELECT line FROM (
    SELECT 'schema ' || nspname AS line FROM app
    UNION ALL SELECT 'extension ' || extname FROM pg_extension
    UNION ALL SELECT o.type || ' ' || o.identity
        FROM app JOIN pg_depend d
          ON d.refclassid = 'pg_namespace'::regclass AND d.refobjid = app.oid AND d.deptype = 'n'
        CROSS JOIN LATERAL pg_identify_object(d.classid, d.objid, 0) o
    UNION ALL SELECT concat_ws(' ', 'column', a.attrelid::regclass, a.attname,
            format_type(a.atttypid, a.atttypmod), a.attnotnull, a.attidentity,
            pg_get_expr(d.adbin, d.adrelid))
        FROM pg_attribute a JOIN rel ON rel.oid = a.attrelid
        LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
        WHERE a.attnum > 0 AND NOT a.attisdropped AND rel.relkind NOT IN ('i', 'I')
    UNION ALL SELECT pg_get_indexdef(i.indexrelid) || CASE WHEN i.indisvalid THEN '' ELSE ' INVALID' END
        FROM pg_index i JOIN rel ON rel.oid = i.indrelid
    UNION ALL SELECT concat_ws(' ', 'constraint', c.conrelid::regclass, c.conname, pg_get_constraintdef(c.oid))
        FROM pg_constraint c JOIN rel ON rel.oid = c.conrelid
) all_of_it WHERE line NOT LIKE '%nestrs\\_migrations%' ORDER BY line";

impl Lab {
    pub(crate) async fn new() -> Self {
        let database = EphemeralDatabase::create::<NoMigrations>()
            .await
            .expect("a database of the test's own");
        let session = session(database.url()).await;
        let mut lab = Self { database, session };
        // The fixture's own, which would make the database one holding tables.
        lab.execute("DROP TABLE seaql_migrations").await;
        lab
    }

    pub(crate) fn url(&self) -> &str {
        self.database.url()
    }

    /// It as a run names it, on whichever server this suite was given.
    pub(crate) fn named(&self) -> String {
        let at: PgConnectOptions = self.url().parse().expect("a Postgres URL");
        let database = at.get_database().expect("the database it names");
        format!("{database} on {}:{}", at.get_host(), at.get_port())
    }

    /// Another session on it.
    pub(crate) async fn session(&self) -> PgConnection {
        session(self.url()).await
    }

    pub(crate) async fn execute(&mut self, statements: &str) {
        let ran = self
            .session
            .execute(sqlx::raw_sql(AssertSqlSafe(statements)));
        ran.await.expect(statements);
    }

    pub(crate) async fn rows<T>(&mut self, query: &str) -> Vec<T>
    where
        T: for<'r> FromRow<'r, PgRow>,
    {
        let rows = self.session.fetch_all(sqlx::raw_sql(AssertSqlSafe(query)));
        let rows = rows.await.expect(query);
        let rows: Result<Vec<T>, _> = rows.iter().map(T::from_row).collect();
        rows.expect(query)
    }

    /// Hold the migration lock, as another run does.
    pub(crate) async fn hold_the_lock(&mut self) {
        self.execute("SELECT pg_advisory_lock(x'6e6573747273'::bigint)")
            .await;
    }

    /// Whether `condition` holds.
    pub(crate) async fn is(&mut self, condition: &str) -> bool {
        let held: Vec<(bool,)> = self.rows(&format!("SELECT ({condition}) IS TRUE")).await;
        held == [(true,)]
    }

    /// The names recorded, in the order they were applied.
    pub(crate) async fn applied(&mut self) -> Vec<String> {
        let names: Vec<(String,)> = self
            .rows("SELECT name FROM nestrs_migrations ORDER BY place")
            .await;
        names.into_iter().map(|(name,)| name).collect()
    }

    pub(crate) async fn schema(&mut self) -> Vec<String> {
        let lines: Vec<(String,)> = self.rows(SCHEMA).await;
        lines.into_iter().map(|(line,)| line).collect()
    }

    /// How many sessions of `migrate` are on it, each as `state` says.
    pub(crate) async fn sessions(&mut self, state: &str) -> usize {
        let query = format!(
            "SELECT pid FROM pg_stat_activity WHERE datname = current_database() \
             AND application_name = 'nestrs migrate' AND {state}"
        );
        let found: Vec<(i32,)> = self.rows(&query).await;
        found.len()
    }

    /// Wait until there are `count` of them.
    pub(crate) async fn until(&mut self, count: usize, state: &str) {
        let lab = tokio::sync::Mutex::new(self);
        wait_for(Duration::from_secs(20), || async {
            lab.lock().await.sessions(state).await == count
        })
        .await;
    }
}

pub(crate) async fn session(url: &str) -> PgConnection {
    let config = DatabaseConfig {
        url: url.into(),
        ..DatabaseConfig::default()
    };
    let dialer = DirectDialer::new(&config, "nestrs test").expect("a URL it takes");
    let (session, _id) = dialer.open().await.expect("it opens");
    session
}

/// A fixture, never a secret.
const ROLE_PASSWORD: &str = "nestrs-e2e-role";

/// A login role of the test's own, dropped with what it was granted however the test ends.
pub(crate) struct Role {
    pub(crate) name: String,
    admin: String,
}

impl Role {
    /// One created with `options`.
    pub(crate) async fn new(lab: &mut Lab, options: &str) -> Self {
        let database: Vec<(String,)> = lab.rows("SELECT current_database()::text").await;
        let role = Self {
            // The database's own name, so no other test's.
            name: format!("{}_role", database[0].0),
            admin: lab.url().to_owned(),
        };
        let create = format!(
            "CREATE ROLE \"{}\" LOGIN PASSWORD '{ROLE_PASSWORD}' {options}",
            role.name
        );
        lab.execute(&create).await;
        role
    }

    /// The test's database, as this role.
    pub(crate) fn url(&self) -> String {
        url_as(&self.admin, &self.name, ROLE_PASSWORD)
    }
}

impl Drop for Role {
    fn drop(&mut self) {
        let name = &self.name;
        on_its_own(
            self.admin.clone(),
            // A session left behind a relay holds locks no one lets go of.
            format!(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename = '{name}'; \
                 REASSIGN OWNED BY \"{name}\" TO CURRENT_USER; DROP OWNED BY \"{name}\"; \
                 DROP ROLE \"{name}\""
            ),
        );
    }
}

/// Run `statements` on the database at `url`, from a `Drop`: a runtime on its own thread,
/// whatever the test's.
pub(crate) fn on_its_own(url: String, statements: String) {
    let _ = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async {
            let mut session = session(&url).await;
            let ran = session.execute(sqlx::raw_sql(AssertSqlSafe(statements)));
            let _ = ran.await;
        });
    })
    .join();
}

impl Folder {
    pub(crate) fn remove(&self, name: &str) {
        std::fs::remove_file(self.file(name)).expect("a file");
    }
}

impl Migrate {
    pub(crate) fn within(&self, environment: &str) -> Self {
        self.clone().var(Environment::var_name(), environment)
    }

    pub(crate) fn json(self) -> Self {
        self.var(EnvPrefix::var("LOG_FORMAT"), "json")
    }

    pub(crate) fn waits(self, waits: Waits) -> Self {
        let millis = [waits.lock, waits.say, waits.table, waits.stop, waits.answer]
            .map(|wait| wait.as_millis().to_string());
        self.var(WAITS.to_owned(), &millis.join(" "))
    }
}

/// The fields of a line printed, a JSON event.
#[track_caller]
fn fields(line: &str) -> serde_json::Value {
    let event: serde_json::Value = serde_json::from_str(line).expect(line);
    event["fields"].clone()
}

/// The last line of `printed`, a JSON event: its fields.
#[track_caller]
pub(crate) fn last_event(printed: &str) -> serde_json::Value {
    fields(printed.lines().last().expect("a line"))
}

/// Each line of `printed`, JSON events, that says `message`: its fields.
pub(crate) fn events(printed: &str, message: &str) -> Vec<serde_json::Value> {
    let said = printed.lines().map(fields);
    said.filter(|said| said["message"] == message).collect()
}
