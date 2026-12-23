//! Covers `src/lease.rs`: a transaction a real server undid is one the lease says so of.

use nest_rs_database::__private::{ErrorClass, Statement};

use crate::harness::{count, notes, pool};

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
