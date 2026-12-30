//! Covers `src/database.rs`: a throwaway database lasts as long as its guard,
//! and one whose process is gone goes with the next.

use std::time::Duration;

use nest_rs_testing::EphemeralDatabase;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use sea_orm_migration::{MigrationTrait, MigratorTrait};

struct NoMigrations;

impl MigratorTrait for NoMigrations {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Vec::new()
    }
}

/// The name of the database `connection` is on.
async fn name(connection: &DatabaseConnection) -> String {
    let query = Statement::from_string(
        connection.get_database_backend(),
        "SELECT current_database()::text",
    );
    let row = connection.query_one_raw(query).await;
    let row = row.expect("Postgres answers").expect("one row");
    row.try_get_by_index(0).expect("a name")
}

/// Whether the server `connection` is on has a database `name`.
async fn stands(connection: &DatabaseConnection, name: &str) -> bool {
    let query = format!("SELECT FROM pg_database WHERE datname = '{name}'");
    let query = Statement::from_string(connection.get_database_backend(), query);
    let row = connection.query_one_raw(query).await;
    row.expect("Postgres answers").is_some()
}

#[tokio::test]
async fn a_database_outlives_every_other_made_while_its_guard_does() {
    let held = EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("a database of the test's own");
    let held_name = name(&held.connection()).await;
    // Made from another database of the server, where a lock taken in the first's is not seen.
    let later = EphemeralDatabase::create_with::<NoMigrations>(held.url())
        .await
        .expect("another");
    let later = later.connection();
    assert!(stands(&later, &held_name).await, "dropped under its test");
    drop(held);
    assert!(!stands(&later, &held_name).await, "left by its guard");
}

#[tokio::test]
async fn a_database_no_process_holds_goes_with_the_next_made() {
    let database = EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("a database of the test's own");
    let connection = database.connection();
    // As a killed process leaves it: no session of its own is on the server any more.
    let orphan = format!("{}_orphan", name(&connection).await);
    connection
        .execute_unprepared(&format!("CREATE DATABASE {orphan}"))
        .await
        .expect("it is created");
    let _next = EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("another");
    // Another process's may be the one dropping it, and not be done yet.
    let gone = async || !stands(&connection, &orphan).await;
    nest_rs_testing::wait_for(Duration::from_secs(60), gone).await;
}
