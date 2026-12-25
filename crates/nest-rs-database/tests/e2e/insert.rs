//! A row inserted on a real server is kept as its fields read it, or not at all.

use nest_rs_database::__private::{EngineError, ErrorClass, Insert, Statement};
use nest_rs_orm::__private::Repo;

use crate::harness::{OnLease as _, Post, define, new, posts};

fn unread(refused: Result<Post, EngineError>) -> String {
    refused
        .map(drop)
        .expect_err("no field reads it")
        .to_string()
}

#[tokio::test]
async fn a_row_no_read_would_answer_is_not_kept() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    define(lease, "ALTER TABLE post ALTER ratio SET DEFAULT 'NaN'").await;
    let insert = || Insert::unscoped(new("a"));
    let rows = Repo::<Post>::unscoped;

    assert_eq!(
        unread(insert().run(lease).await),
        "`Post.ratio` reads double precision, and its column holds a NaN, so the write is not kept"
    );
    assert_eq!(rows().all_on(lease).await.expect("it reads"), []);

    lease.run(&Statement::begin()).await.expect("it opens");
    let kept = insert().set(Post::ratio, 0.5).run(lease).await;
    kept.expect("its fields read it");
    unread(Insert::unscoped(new("b")).run(lease).await);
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
        unread(insert().run(lease).await),
        "a trigger of its table kept the row of `Post` out, so the write is not kept"
    );
}
