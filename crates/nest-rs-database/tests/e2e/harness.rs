//! A database of a test's own on the suite's Postgres, the pool on it and an app on that.

use std::time::Duration;

use nest_rs_config::ConfigService;
use nest_rs_core::{App, Module};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    DatabaseConfig, DatabasePool, EngineError, Entity, Json, Lease, Statement, Timestamp, keyed,
};
use nest_rs_orm::__private::{Migration, RepoSelect, TestDatabase, migrations};
use nest_rs_orm_macros::{column_group, entity};
use nest_rs_testing::{EphemeralDatabase, LogCapture, load_project_env};
use sea_orm::ConnectionTrait as _;
use sea_orm_migration::{MigrationTrait, MigratorTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Every row of the table [`notes`] creates.
pub(crate) const NOTES: Statement =
    Statement::read("SELECT", Some("notes"), "SELECT id FROM notes");

/// What a select reads on a lease its test holds, past the unit of work `Repo` runs it in.
pub(crate) trait OnLease<E: Entity> {
    /// Every row it reads.
    async fn all_on(self, lease: &mut Lease) -> Result<Vec<E>, EngineError>;
    /// The first row it reads.
    async fn one_on(self, lease: &mut Lease) -> Result<Option<E>, EngineError>;
    /// The row whose key is `id`, where it is one of them.
    async fn find_on(self, id: E::Key, lease: &mut Lease) -> Result<Option<E>, EngineError>;
}

impl<E: Entity> OnLease<E> for RepoSelect<E> {
    async fn all_on(self, lease: &mut Lease) -> Result<Vec<E>, EngineError> {
        let statement = self.statement().expect("everyone's rows ask for no caller");
        lease.answered(statement, E::read).await
    }

    async fn one_on(self, lease: &mut Lease) -> Result<Option<E>, EngineError> {
        Ok(self.limit(1).all_on(lease).await?.pop())
    }

    async fn find_on(self, id: E::Key, lease: &mut Lease) -> Result<Option<E>, EngineError> {
        self.filter(keyed::<E>(id)).one_on(lease).await
    }
}

/// Each line the statements said since the last call, as its summary.
pub(crate) fn said(logs: &LogCapture, past: &mut usize) -> Vec<String> {
    let lines = logs.find(ORM, "statement");
    let new = lines[*past..].iter();
    let new = new.map(|line| line.field("summary").expect("a summary"));
    let new = new.collect();
    *past = lines.len();
    new
}

struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

/// A database holding nothing.
pub(crate) async fn empty() -> EphemeralDatabase {
    EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("a database of the test's own")
}

/// One holding what `statements` make.
pub(crate) async fn holding(statements: &str) -> EphemeralDatabase {
    let database = empty().await;
    execute(&database, statements).await;
    database
}

/// Past what any boot of this suite takes: a guard, never a pace.
pub(crate) const LONG: Duration = Duration::from_secs(30);

/// An app of `M` on `database`, or the text its boot is refused with, below what names the
/// pool's factory, where the database's address and name read `blog`.
pub(crate) async fn boot<M: Module + 'static>(
    database: &EphemeralDatabase,
    connect_timeout: Duration,
) -> Result<App, String> {
    let config = DatabaseConfig {
        url: database.url().into(),
        connect_timeout,
        ..DatabaseConfig::default()
    };
    let app = App::builder().provide(config).module::<M>().build().await;
    app.map_err(|refused| {
        let (_, at) = database.url().rsplit_once('@').expect("a URL");
        let at = at.split('?').next().expect("its address");
        let said: Vec<_> = refused.chain().skip(1).map(ToString::to_string).collect();
        said.join(": ").replace(at, "blog")
    })
}

/// The first line of a refusal that says what differs.
pub(crate) const REFUSED: &str = "The database at blog is not what this app's entities say; \
                                  run `migrate up`, or draft what follows with `nestrs g migration <name>`:";

/// The text the boot of `M` on `database` is refused with.
pub(crate) async fn refused<M: Module + 'static>(database: &EphemeralDatabase) -> String {
    let refused = boot::<M>(database, LONG).await.err();
    refused.expect("a refusal")
}

/// A database holding one table, `notes`, whose `id` defaults to the next one.
pub(crate) async fn notes() -> EphemeralDatabase {
    holding(
        "CREATE TABLE notes (
             id serial PRIMARY KEY,
             parent int REFERENCES notes (id) DEFERRABLE INITIALLY DEFERRED
         )",
    )
    .await
}

/// Run `statement` past the pool under test.
pub(crate) async fn execute(database: &EphemeralDatabase, statement: &str) {
    let connection = database.connection();
    connection
        .execute_unprepared(statement)
        .await
        .expect("the suite's own role runs it");
}

/// `count`, asked of the server's statistics on this database.
pub(crate) async fn asked(database: &EphemeralDatabase, count: &str) -> i64 {
    let statement = sea_orm::Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!("SELECT {count} AS count"),
    );
    let row = database.connection().query_one_raw(statement).await;
    let row = row.expect("the server's statistics").expect("one row");
    row.try_get("", "count").expect("a count")
}

/// A pool on `url`, every other setting its default.
pub(crate) fn pool(url: impl Into<String>) -> DatabasePool {
    DatabasePool::new(&DatabaseConfig {
        url: url.into().into(),
        ..DatabaseConfig::default()
    })
    .expect("a URL it takes")
}

/// How many rows `notes` holds.
pub(crate) async fn count(lease: &mut Lease) -> u64 {
    lease.run(&NOTES).await.expect("the notes")
}

const POSTS: &[Migration] = migrations!["20260101_000000_create_post"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Preferences {
    pub(crate) theme: String,
    #[serde(default)]
    pub(crate) retries: u8,
}

#[column_group]
#[derive(PartialEq)]
pub(crate) struct Address {
    pub(crate) street: String,
    pub(crate) city: String,
}

/// A row of the one table of [`posts`].
#[entity(unique(org_id, slug))]
#[derive(PartialEq)]
pub(crate) struct Post {
    pub(crate) id: Uuid,
    pub(crate) org_id: i64,
    #[column(unique)]
    pub(crate) email: Option<String>,
    pub(crate) slug: String,
    pub(crate) title: String,
    #[column(default)]
    pub(crate) votes: i32,
    #[column(default)]
    pub(crate) ratio: f64,
    pub(crate) labels: Option<Vec<String>>,
    pub(crate) preferences: Option<Json<Preferences>>,
    pub(crate) billing: Option<Address>,
    pub(crate) created_at: Timestamp,
    pub(crate) updated_at: Timestamp,
    pub(crate) deleted_at: Option<Timestamp>,
}

/// One to insert, told apart by its slug and its email.
pub(crate) fn new(slug: &str) -> NewPost {
    NewPost {
        org_id: 7,
        email: Some(format!("{slug}@b.c")),
        slug: slug.into(),
        title: "First".into(),
        labels: None,
        preferences: None,
        billing: None,
    }
}

/// A database holding the table of [`Post`], and a pool on it.
pub(crate) async fn posts() -> (TestDatabase, DatabasePool) {
    load_project_env();
    let url = ConfigService::for_namespace("seaorm").get("URL");
    let server = DatabaseConfig {
        url: url.expect("it reads").expect("the suite's server").into(),
        ..DatabaseConfig::default()
    };
    let database = TestDatabase::create_with(server, POSTS).await;
    let database = database.expect("a database of the test's own");
    let pool = pool(database.url());
    (database, pool)
}

/// Run `text`, which defines what a test alone needs.
pub(crate) async fn define(lease: &mut Lease, text: &'static str) {
    let defined = lease.run(&Statement::write("DDL", None, text)).await;
    defined.expect(text);
}
