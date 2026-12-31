//! Covers `src/engines/postgres.rs`: what a real server's refusals read as.

use std::time::Duration;

use nest_rs_database::__private::{DatabaseConfig, DatabasePool, ErrorClass, Statement};
use nest_rs_testing::LogCapture;

use crate::harness::{asked, execute, notes, pool};

const fn write(text: &'static str) -> Statement {
    Statement::write("INSERT", Some("notes"), text)
}

const RUNNING: &str = "(SELECT count(*) FROM pg_stat_activity WHERE state = 'active' \
                        AND datname = current_database() AND application_name = 'nestrs')";
/// Under the 15 seconds the statements are bound to.
const SOON: Duration = Duration::from_secs(10);

/// The server lets go of what its callers gave up, one waiting on a row's lock among
/// them, long before the statements' own bound: the most holds there too.
#[tokio::test]
async fn a_statement_given_up_leaves_the_server_soon_after() {
    let database = notes().await;
    execute(&database, "INSERT INTO notes VALUES (1)").await;
    let holding = pool(database.url());
    let mut holder = holding.lease().await.expect("a connection");
    let lock = write("SELECT id FROM notes WHERE id = 1 FOR UPDATE");
    holder.run(&Statement::begin()).await.expect("it opens");
    holder.run(&lock).await.expect("the lock");

    let calling = pool(database.url());
    let sleep = write("SELECT pg_sleep(60)");
    let calls = [lock, sleep.clone(), sleep].map(|statement| {
        let pool = calling.clone();
        tokio::spawn(async move { pool.lease().await.expect("a place").run(&statement).await })
    });
    let running = async |count| asked(&database, RUNNING).await == count;
    nest_rs_testing::wait_for(SOON, || running(3)).await;
    calls.iter().for_each(|call| call.abort());
    nest_rs_testing::wait_for(SOON, || running(0)).await;
}

/// What the server quotes is made in SQL, so no text of ours holds it.
#[tokio::test]
async fn a_refusal_says_its_code_and_the_names_of_the_schema_and_no_value() {
    let database = notes().await;
    let logs = LogCapture::install();
    let pool = DatabasePool::new(&DatabaseConfig {
        url: database.url().into(),
        statement_timeout: Duration::from_secs(14),
        ..DatabaseConfig::default()
    })
    .expect("a URL it takes");
    let mut lease = pool.lease().await.expect("a connection");
    lease
        .run(&write("INSERT INTO notes VALUES (71077)"))
        .await
        .expect("the first");
    for (statement, class, said) in [
        (
            write("INSERT INTO notes VALUES (71077)"),
            ErrorClass::UniqueViolation,
            "database error 23505 on constraint \"notes_pkey\", table \"notes\"",
        ),
        (
            write("DO $$ BEGIN RAISE 'for %', lower('MARKED-ROW'); END $$"),
            ErrorClass::Refused,
            "database error P0001, writing to \"notes\"",
        ),
        (
            // Cancelled by itself, and only under the bound the pool set.
            write(
                "DO $$ BEGIN IF current_setting('statement_timeout') = '14s' THEN \
                 PERFORM pg_cancel_backend(pg_backend_pid()); PERFORM pg_sleep(30); \
                 END IF; END $$",
            ),
            ErrorClass::Cancelled,
            "database error 57014, writing to \"notes\"",
        ),
        (
            Statement::read("SELECT", Some("notes"), "SELECT 1 / 0"),
            ErrorClass::Rejected,
            "database error 22012, reading \"notes\"",
        ),
        (
            write("SELECT pg_terminate_backend(pg_backend_pid())"),
            ErrorClass::ConnectionLost,
            "database error 57P01",
        ),
    ] {
        let refused = lease.run(&statement).await.expect_err(said);
        assert_eq!(
            (refused.class(), refused.to_string().as_str()),
            (class, said)
        );
    }
    assert!(!logs.quotes("marked-row"), "{:#?}", logs.events());
}
