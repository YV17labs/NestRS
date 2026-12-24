//! A database of a test's own on the suite's Postgres, and the pool on it.

use nest_rs_database::__private::{DatabaseConfig, DatabasePool, Lease, Statement};
use nest_rs_testing::EphemeralDatabase;
use sea_orm::ConnectionTrait as _;
use sea_orm_migration::{MigrationTrait, MigratorTrait};

/// Every row of the table [`notes`] creates.
pub(crate) const NOTES: Statement =
    Statement::read("SELECT", Some("notes"), "SELECT id FROM notes");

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

/// A database holding one table, `notes`, whose `id` defaults to the next one.
pub(crate) async fn notes() -> EphemeralDatabase {
    let database = empty().await;
    execute(
        &database,
        "CREATE TABLE notes (
             id serial PRIMARY KEY,
             parent int REFERENCES notes (id) DEFERRABLE INITIALLY DEFERRED
         )",
    )
    .await;
    database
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
