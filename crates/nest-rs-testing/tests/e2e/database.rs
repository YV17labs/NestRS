//! Covers `src/database.rs`: a throwaway database stands while a session holds
//! it, however old, and an old one no session holds goes with the next made.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nest_rs_testing::EphemeralDatabase;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use sea_orm_migration::{MigrationTrait, MigratorTrait};

struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

async fn database() -> EphemeralDatabase {
    EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("a database of the test's own")
}

async fn run(connection: &DatabaseConnection, sql: &str) {
    let ran = connection.execute_unprepared(sql).await;
    ran.unwrap_or_else(|refused| panic!("{sql}: {refused}"));
}

/// Whether `query` finds a row.
async fn finds(connection: &DatabaseConnection, query: &str) -> bool {
    let query = Statement::from_string(connection.get_database_backend(), query);
    let row = connection.query_one_raw(query).await;
    row.expect("Postgres answers").is_some()
}

async fn stands(connection: &DatabaseConnection, name: &str) -> bool {
    let query = format!("SELECT FROM pg_database WHERE datname = '{name}'");
    finds(connection, &query).await
}

/// The key a database named `name` is held by.
fn key(name: &str) -> String {
    format!("hashtextextended('{name}', 0)")
}

/// As the harness names a database it created `nanos` after the epoch.
fn named_at(nanos: u128) -> String {
    format!("nestrs_ephemeral_{}_{nanos}_test", std::process::id())
}

async fn made_at(nanos: u128, connection: &DatabaseConnection) -> String {
    let name = named_at(nanos);
    run(connection, &format!("CREATE DATABASE {name}")).await;
    name
}

#[tokio::test]
async fn a_database_a_session_holds_stands_however_old() {
    let holder = database().await;
    let holder = holder.connection();
    let old = named_at(1);
    // Before it is made, or a test beside this one drops it; and from another database than
    // the one the next is made from.
    run(&holder, &format!("SELECT pg_advisory_lock({})", key(&old))).await;
    run(&holder, &format!("CREATE DATABASE {old}")).await;

    let _next = database().await;
    assert!(stands(&holder, &old).await, "dropped under its test");
    run(&holder, &format!("DROP DATABASE {old}")).await;
}

#[tokio::test]
async fn a_database_is_held_until_its_guard_drops() {
    let other = database().await;
    let other = other.connection();
    let database = database().await;
    let name = database.url().rsplit('/').next().expect("a database");
    let name = name.split('?').next().expect("its name").to_owned();
    let held = format!(
        "SELECT FROM pg_locks WHERE locktype = 'advisory' AND granted \
         AND (classid::bigint << 32 | objid::bigint) = {}",
        key(&name)
    );
    assert!(finds(&other, &held).await, "no session holds {name}");
    drop(database);
    assert!(!stands(&other, &name).await, "left by its guard");
    let freed = async || !finds(&other, &held).await;
    nest_rs_testing::wait_for(Duration::from_secs(60), freed).await;
}

#[tokio::test]
async fn a_database_no_session_holds_goes_once_it_is_five_minutes_old() {
    let connection = database().await;
    let connection = connection.connection();
    let old = made_at(2, &connection).await;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let young = made_at(now.expect("past the epoch").as_nanos(), &connection).await;

    let _next = database().await;
    // Another process may be the one dropping it, and not be done yet.
    let gone = async || !stands(&connection, &old).await;
    nest_rs_testing::wait_for(Duration::from_secs(60), gone).await;
    assert!(
        stands(&connection, &young).await,
        "it may be one being made"
    );
    run(&connection, &format!("DROP DATABASE {young}")).await;
}
