//! Covers `src/lease.rs`: a transaction a real server undid is one the lease says so of.

use nest_rs_database::__private::{DatabaseConfig, DatabasePool, ErrorClass, Pooler, Statement};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;
use nest_rs_testing::LogCapture;

use crate::harness::{OnLease as _, count, empty, execute, notes, pool, said};

const fn insert(text: &'static str) -> Statement {
    Statement::write("INSERT", Some("notes"), text)
}

const INSERT: Statement = insert("INSERT INTO notes DEFAULT VALUES");

#[tokio::test]
async fn a_commit_that_keeps_nothing_says_so_and_ends_its_transaction() {
    let database = notes().await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");

    lease.run(&Statement::begin()).await.expect("it opens");
    lease.run(&INSERT).await.expect("the write");
    lease
        .run(&insert("INSERT INTO notes VALUES (1)"))
        .await
        .expect_err("the same key");
    let undone = lease
        .run(&Statement::commit())
        .await
        .expect_err("nothing is kept");
    assert_eq!(undone.class(), ErrorClass::TransactionAborted);

    // A deferred constraint is met by the `COMMIT` itself.
    lease.run(&Statement::begin()).await.expect("it opens");
    lease
        .run(&insert("INSERT INTO notes VALUES (2, 7)"))
        .await
        .expect("it waits");
    let refused = lease
        .run(&Statement::commit())
        .await
        .expect_err("it is met");
    assert_eq!(refused.code(), Some("23503"));

    lease.run(&INSERT).await.expect("a write of its own");
    drop(lease);
    let mut lease = pool.lease().await.expect("the same connection");
    assert_eq!(count(&mut lease).await, 1);
}

#[entity]
struct Note {
    id: i64,
    title: String,
}

/// Another reading of `note`, with a column no field reads.
#[expect(dead_code, reason = "it is refused, so no field of it is read")]
#[entity(table = "note")]
struct Tagged {
    id: i64,
    /// A `citext`, which no field reads, and whose OID sqlx asks the catalog for between
    /// the two exchanges.
    tag: String,
}

/// A statement its session keeps prepared.
#[expect(dead_code, reason = "its rows are counted")]
#[entity(table = "pg_prepared_statements")]
struct Prepared {
    #[column(key)]
    name: String,
}

#[tokio::test]
async fn with_no_pooler_a_statement_with_values_is_prepared_once_per_connection() {
    let database = empty().await;
    execute(
        &database,
        "CREATE TABLE note (id bigint PRIMARY KEY, title text NOT NULL)",
    )
    .await;
    let pool = pool(database.url());
    let mut lease = pool.lease().await.expect("a connection");
    for id in 1..=2 {
        let notes = Repo::<Note>::unscoped().filter(Note::id.eq(id));
        assert!(notes.all_on(&mut lease).await.expect("it reads").is_empty());
    }
    let held = Repo::<Prepared>::unscoped()
        .limit(None)
        .statement()
        .unwrap();
    // The two reads share one, and the count itself is the other.
    assert_eq!(lease.run(&held).await.expect("it reads"), 2);
}

#[tokio::test]
async fn behind_a_pooler_a_read_runs_in_a_transaction_of_its_own_or_in_the_one_open() {
    let database = empty().await;
    execute(
        &database,
        "CREATE EXTENSION citext;
         CREATE TABLE note (id bigint PRIMARY KEY, title text NOT NULL, tag citext);
         INSERT INTO note VALUES (1, 'First', 'x')",
    )
    .await;
    let logs = LogCapture::install();
    let pool = DatabasePool::new(&DatabaseConfig {
        url: database.url().into(),
        pooler: Some(Pooler::Transaction),
        ..DatabaseConfig::default()
    })
    .expect("a URL it takes");
    let mut lease = pool.lease().await.expect("a connection");
    let mut past = 0;

    let note = Repo::<Note>::unscoped()
        .limit(None)
        .one_on(&mut lease)
        .await;
    let note = note.expect("it reads").expect("the one there");
    assert_eq!((note.id, note.title.as_str()), (1, "First"));
    assert_eq!(said(&logs, &mut past), ["BEGIN", "SELECT note", "COMMIT"]);

    let counted = Repo::<Note>::unscoped().limit(None).statement().unwrap();
    assert_eq!(lease.run(&counted).await.expect("it reads"), 1);
    assert_eq!(said(&logs, &mut past), ["BEGIN", "SELECT note", "COMMIT"]);

    let unread = Repo::<Tagged>::unscoped()
        .limit(None)
        .all_on(&mut lease)
        .await;
    let unread = unread.map(drop).expect_err("no field reads it");
    assert_eq!(unread.class(), ErrorClass::Unreadable);
    assert_eq!(said(&logs, &mut past), ["BEGIN", "SELECT note", "ROLLBACK"]);

    lease.run(&Statement::begin()).await.expect("it opens");
    let notes = Repo::<Note>::unscoped()
        .limit(None)
        .all_on(&mut lease)
        .await;
    assert_eq!(notes.expect("it reads").len(), 1);
    assert_eq!(said(&logs, &mut past), ["BEGIN", "SELECT note"]);
}

/// The server undoes a transaction that failed where it is asked to keep it, and says no error.
#[tokio::test]
async fn a_commit_the_server_does_not_make_is_never_told_made() {
    const FAILS: Statement = Statement::read("SELECT", None, "BEGIN; SELECT 1 / 0");
    let database = empty().await;
    let pool = pool(database.url());
    for (first, refused) in [(None, "25P01"), (Some(FAILS), "25P02")] {
        let mut lease = pool.lease().await.expect("a connection");
        if let Some(first) = first {
            lease.run(&first).await.expect_err("it divides by zero");
        }
        let kept = lease.run(&Statement::commit()).await;
        let met = kept.expect_err("nothing was there to keep");
        assert_eq!(met.code(), Some(refused));
    }
    let mut next = pool.lease().await.expect("a connection");
    next.run(&Statement::read("SELECT", None, "SELECT 1"))
        .await
        .expect("in no transaction");
}
