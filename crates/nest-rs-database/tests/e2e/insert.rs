//! A row inserted on a real server is kept as its fields read it, or not at all.

use nest_rs_database::__private::{EngineError, Entity as _, ErrorClass, Lease, Statement};
use nest_rs_orm::__private::{Repo, RepoInsert};

use crate::harness::{OnLease as _, Post, define, new, posts};

/// What `insert` answers on a lease its test holds, past the unit of work `Repo` runs it in.
async fn inserted(insert: RepoInsert<Post, ()>, lease: &mut Lease) -> Result<Post, EngineError> {
    let insert = insert.statement().expect("nobody's rules are read");
    lease.inserted(insert, Post::info(), Post::read).await
}

async fn unread(insert: RepoInsert<Post, ()>, lease: &mut Lease) -> String {
    let refused = inserted(insert, lease).await.map(drop);
    refused.expect_err("no field reads it").to_string()
}

#[tokio::test]
async fn a_row_no_read_would_answer_is_not_kept() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    define(lease, "ALTER TABLE post ALTER ratio SET DEFAULT 'NaN'").await;
    let insert = || Repo::unscoped().insert(new("a"));
    let rows = || Repo::<Post>::unscoped().limit(None);

    assert_eq!(
        unread(insert(), lease).await,
        "`Post.ratio` reads double precision, and its column holds a NaN, so nothing it wrote is kept"
    );
    assert_eq!(rows().all_on(lease).await.expect("it reads"), []);

    lease.run(&Statement::begin()).await.expect("it opens");
    let kept = inserted(insert().set(Post::ratio, 0.5), lease).await;
    kept.expect("its fields read it");
    unread(Repo::unscoped().insert(new("b")), lease).await;
    let undone = lease.run(&Statement::commit()).await;
    let undone = undone.expect_err("one of its rows is missing");
    assert_eq!(undone.class(), ErrorClass::TransactionAborted);
    assert_eq!(rows().all_on(lease).await.expect("it reads"), []);

    define(
        lease,
        "CREATE FUNCTION nothing() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NULL; END';
         CREATE TRIGGER nothing BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION nothing()",
    )
    .await;
    assert_eq!(
        unread(insert(), lease).await,
        "a trigger of its table kept the row of `Post` out, so nothing it wrote is kept"
    );
}
