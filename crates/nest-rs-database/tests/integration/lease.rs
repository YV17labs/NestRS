//! Covers `src/lease.rs` and `src/connection.rs`: each statement says one line and
//! records one operation, never by a value; a wait that runs out closes its
//! connection; nothing that may have been done is sent twice; and what is never sent keeps
//! a transaction that writes from being committed.

use std::sync::Mutex;
use std::time::Duration;

use nest_rs_core::client_operation::{ClientOperation, DB_QUERY_SUMMARY};
use nest_rs_database::__private::target::{DATABASE, ORM};
use nest_rs_database::__private::{
    Condition, DatabaseConfig, DatabasePool, EngineError, Entity as _, ErrorClass, Lease, Statement,
};
use nest_rs_orm::__private::{Repo, RepoSelect};
use nest_rs_orm_macros::{condition, entity};
use nest_rs_testing::LogCapture;

use crate::postgres_peer::{Login, MARKED, PostgresPeer, Refusal, Reply, pool_on};
use nest_rs_testing::__private::StillClock;

const TEXT: &str = "SELECT id FROM posts";
const READ: Statement = Statement::read("SELECT", Some("posts"), TEXT);
const INSERT: &str = "INSERT INTO posts DEFAULT VALUES";
const WRITE: Statement = Statement::write("INSERT", Some("posts"), INSERT);

/// Each operation recorded: its attributes, and its class where it failed.
static RECORDED: Mutex<Vec<(Vec<String>, Option<String>)>> = Mutex::new(Vec::new());

fn capture(operation: &ClientOperation<'_>) {
    let attributes = operation.attributes().iter();
    RECORDED.lock().expect("the operations").push((
        attributes
            .map(|(key, value)| format!("{key}={value}"))
            .collect(),
        operation.error_type().map(str::to_owned),
    ));
}

#[tokio::test]
async fn a_statement_says_one_line_and_records_one_operation_and_no_value_of_a_row() {
    nest_rs_core::__private::set_client_recorder(capture, true);
    let logs = LogCapture::install();
    let peer = PostgresPeer::start().await;
    peer.script(|script| {
        script.replies = vec![
            (TEXT, Reply::Done("SELECT 3")),
            (INSERT, Reply::Refused(Refusal::error("23505"))),
        ];
    });
    let mut lease = peer.pool().lease().await.expect("a connection");
    let refused = lease.run(&WRITE).await.expect_err("it is refused");
    assert_eq!(refused.class(), ErrorClass::UniqueViolation);
    assert_eq!(refused.code(), Some("23505"));
    assert_eq!(lease.run(&READ).await.expect("its session goes on"), 3);

    let lines = logs.find(ORM, "statement");
    let field = |at: usize, name| lines[at].field(name);
    assert_eq!(
        field(0, "error").as_deref(),
        Some("database error 23505 on constraint \"posts_pkey\"")
    );
    assert_eq!(field(1, "summary").as_deref(), Some("SELECT posts"));
    assert_eq!(field(1, "rows").as_deref(), Some("3"));
    assert_eq!(field(1, "text").as_deref(), Some(TEXT));
    assert!(!logs.quotes(MARKED), "{:#?}", logs.events());
    assert!(!nest_rs_testing::printed(&refused).contains(MARKED));

    let recorded = RECORDED.lock().expect("the operations");
    let [(_, failed), (attributes, answered)] = &recorded[..] else {
        panic!("one each: {recorded:?}");
    };
    assert_eq!((failed.as_deref(), answered), (Some("23505"), &None));
    assert!(attributes.contains(&format!("{DB_QUERY_SUMMARY}=SELECT posts")));
    assert!(!attributes.iter().any(|said| said.contains(TEXT)));
}

#[tokio::test]
async fn a_statement_nothing_answers_ends_a_second_past_its_bound_and_is_sent_once() {
    let clock = StillClock::hold();
    for (statement, text) in [(READ, TEXT), (WRITE, INSERT)] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![(text, Reply::Silent)]);
        let mut lease = peer.pool().lease().await.expect("a connection");
        let running = tokio::spawn(async move {
            let met = [lease.run(&statement).await, lease.run(&READ).await];
            met.map(|met| met.map_err(|met| met.class()))
        });
        clock.until(|| !peer.heard()[0].queries.is_empty()).await;
        clock.advance(Duration::from_secs(15)).await;
        let waited = clock.advance_until(|| running.is_finished()).await;
        assert!(waited <= Duration::from_millis(1_010), "{waited:?}");
        assert_eq!(
            running.await.expect("it ran"),
            [Err(ErrorClass::Unanswered), Err(ErrorClass::ConnectionLost)]
        );
        assert_eq!(peer.heard()[0].queries, [text], "nothing more was sent");
        assert_eq!(peer.accepted(), 1);
    }
}

#[tokio::test]
async fn a_panic_of_the_driver_is_said_once_and_loses_its_connection() {
    let logs = LogCapture::install();
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.replies = vec![(TEXT, Reply::Bodiless)]);
    let mut lease = peer.pool().lease().await.expect("a connection");
    let lost = lease.run(&READ).await.expect_err("the driver panicked");
    assert_eq!(lost.class(), ErrorClass::ConnectionLost);
    let line = logs.expect_one(DATABASE, "the database driver panicked");
    assert_eq!(line.level, "error");
}

/// How many times `peer` was sent `text`.
fn sent(peer: &PostgresPeer, text: &str) -> usize {
    let heard = peer.heard();
    let queries = heard.iter().flat_map(|heard| &heard.queries);
    queries.filter(|query| query.ends_with(text)).count()
}

/// A lease of `pool` on a connection that came idle.
async fn idle(pool: &DatabasePool) -> Lease {
    drop(pool.lease().await.expect("a connection"));
    pool.lease().await.expect("the same, idle since")
}

#[tokio::test]
async fn a_read_or_a_begin_whose_idle_connection_is_dead_is_sent_once_more() {
    for (statement, text) in [(READ, TEXT), (Statement::begin(), "BEGIN")] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![(text, Reply::Lost)]);
        let mut lease = idle(&peer.pool()).await;
        lease.run(&statement).await.expect("sent once more");
        assert_eq!(sent(&peer, text), 2);
    }
}

#[tokio::test]
async fn a_write_and_whatever_follows_a_first_statement_are_sent_once() {
    for (first, statement, text) in [
        (None, WRITE, INSERT),
        (Some(WRITE), READ, TEXT),
        (Some(Statement::begin()), Statement::commit(), "COMMIT"),
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![(text, Reply::Lost)]);
        let mut lease = idle(&peer.pool()).await;
        if let Some(first) = first {
            lease.run(&first).await.expect("it is done");
        }
        let lost = lease.run(&statement).await.expect_err("its answer is lost");
        assert_eq!(lost.class(), ErrorClass::ConnectionLost);
        assert_eq!(sent(&peer, text), 1);
    }
}

#[expect(
    dead_code,
    reason = "its statement is refused, so no row of it is read"
)]
#[entity]
struct Post {
    id: i64,
    title: String,
}

/// A read binding one value more than a statement carries.
fn crowded() -> RepoSelect<Post> {
    let ids = (0..65_536).map(|id| Post::id.eq(id));
    Repo::unscoped().filter(ids.fold(Condition::never(), |any, one| any | one))
}

/// What `select` reads on `lease`.
async fn read(select: RepoSelect<Post>, lease: &mut Lease) -> Result<Vec<Post>, EngineError> {
    let statement = select.statement().expect("everyone's rows");
    lease.answered(statement, Post::read).await
}

/// Whether anything `peer` was sent was prepared, as whatever holds a value is.
fn prepared(peer: &PostgresPeer) -> bool {
    let mut tags = peer.heard().into_iter().flat_map(|heard| heard.tags);
    tags.any(|tag| tag == 'P')
}

/// One statement of a transaction.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Again, which the server warns of and changes nothing by.
    Begin,
    Read,
    Write,
    /// A read never sent.
    Crowded,
    /// A write never sent.
    Unwritable,
}

impl Step {
    async fn take(self, lease: &mut Lease) {
        let sent = match self {
            Self::Begin => Statement::begin(),
            Self::Read => READ,
            Self::Write => WRITE,
            Self::Crowded => {
                let refused = read(crowded(), lease).await.map(drop);
                let refused = refused.expect_err("it holds too much").class();
                assert_eq!(refused, ErrorClass::TooLarge);
                assert!(!refused.may_clear());
                return;
            }
            Self::Unwritable => {
                let new = NewPost { title: "\0".into() };
                let insert = Repo::unscoped().insert(new).statement();
                let insert = insert.expect("nobody's rules are read");
                let refused = lease.one(insert, Post::info(), Post::read).await;
                let refused = refused.map(drop);
                let said = refused.expect_err("no text holds it").to_string();
                assert!(said.starts_with("`Post.title` is not written"), "{said}");
                return;
            }
        };
        lease.run(&sent).await.expect("the transaction goes on");
    }
}

#[tokio::test]
async fn a_transaction_that_writes_is_never_committed_without_one_of_its_statements() {
    use Step::{Begin, Crowded, Read, Unwritable, Write};
    for (steps, kept) in [
        (&[Write, Read][..], true),
        (&[Crowded, Read], true),
        (&[Crowded, Begin, Write], false),
        (&[Write, Crowded, Read], false),
        (&[Unwritable, Read], false),
    ] {
        let peer = PostgresPeer::start().await;
        let pool = peer.pool();
        let mut lease = idle(&pool).await;
        lease.run(&Statement::begin()).await.expect("it opens");
        for step in steps {
            step.take(&mut lease).await;
        }
        let ended = lease.run(&Statement::commit()).await;
        let ended = ended.map(drop).map_err(|met| met.class());
        let undone = Err(ErrorClass::TransactionAborted);
        assert_eq!(ended, if kept { Ok(()) } else { undone }, "{steps:?}");
        let ends = [sent(&peer, "COMMIT"), sent(&peer, "ROLLBACK")];
        assert_eq!(ends, if kept { [1, 0] } else { [0, 1] }, "{steps:?}");
        drop(lease);
        drop(pool.lease().await.expect("the same connection"));
        assert_eq!(peer.accepted(), 1);
        assert!(!prepared(&peer), "what holds a value was never sent");
    }
}

#[tokio::test]
async fn a_write_outside_a_transaction_runs_in_one_of_its_own() {
    let peer = PostgresPeer::start().await;
    let mut lease = idle(&peer.pool()).await;
    let asked = peer.heard()[0].queries.len();
    Step::Unwritable.take(&mut lease).await;
    assert_eq!(peer.heard()[0].queries[asked..], ["BEGIN", "ROLLBACK"]);
}

#[tokio::test]
async fn a_text_no_column_holds_is_never_sent_and_its_transaction_goes_on() {
    let logs = LogCapture::install();
    let peer = PostgresPeer::start().await;
    let mut lease = idle(&peer.pool()).await;
    lease.run(&Statement::begin()).await.expect("it opens");
    let marked = format!("{MARKED}\0");
    for asked in [
        Post::title.eq(&marked),
        Post::title.contains(&marked),
        Post::title.is_in(["a", &marked]),
        condition!("lower({Post::title}) = {marked}"),
    ] {
        let refused = read(Repo::unscoped().filter(asked), &mut lease);
        let refused = refused.await.map(drop).expect_err("no text holds it");
        assert_eq!(refused.class(), ErrorClass::Unwritable);
        assert!(!refused.class().may_clear());
        assert!(refused.to_string().contains("NUL"), "{refused}");
    }
    lease.run(&READ).await.expect("its transaction goes on");
    let kept = lease.run(&Statement::commit()).await;
    kept.expect("it is as the server holds it");
    assert_eq!((peer.accepted(), sent(&peer, "COMMIT")), (1, 1));
    assert!(!prepared(&peer), "it was never sent");
    assert!(!logs.quotes(MARKED), "{:#?}", logs.events());
}

#[tokio::test]
async fn a_row_met_by_a_column_two_may_hold_alike_is_refused_unsent_naming_it() {
    let peer = PostgresPeer::start().await;
    let mut lease = idle(&peer.pool()).await;
    let new = || NewPost {
        title: MARKED.into(),
    };
    for met in [
        (Repo::unscoped().insert(new()).or_existing(Post::title)).statement(),
        (Repo::unscoped().insert(new()).or_update(Post::title)).statement(),
    ] {
        let refused = lease.run(&met.expect("nobody's rules are read")).await;
        let refused = refused.expect_err("two posts may hold one title");
        assert_eq!(refused.class(), ErrorClass::Unwritable);
        let said = refused.to_string();
        assert!(
            said.contains("`Post.title`") && said.contains("names none of them"),
            "{said}"
        );
        assert!(!said.contains(MARKED), "{said}");
    }
    assert!(!prepared(&peer), "it was never sent");
}

/// The dial it was being sent again on ends with the pool.
#[tokio::test]
async fn once_the_pool_closes_nothing_is_dialled_or_sent_again() {
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    let mut lease = idle(&pool).await;
    peer.script(|script| {
        script.login = Login::Refused(Refusal::fatal("57P03", "starting up"));
        script.replies = vec![(TEXT, Reply::Lost)];
    });
    let read = READ;
    let (closed, ()) = tokio::join!(lease.run(&read), async {
        nest_rs_testing::wait_until(Duration::from_secs(10), || peer.accepted() > 1).await;
        pool.close().await;
    });
    assert_eq!(
        closed.expect_err("the pool closed").class(),
        ErrorClass::Closed
    );
    let dialled = peer.accepted();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(peer.accepted(), dialled, "none after the close");
    assert_eq!(sent(&peer, TEXT), 1);
}

/// A lease dropped inside its transaction, or halfway through a statement, leaves
/// nothing the next caller could be lent.
#[tokio::test]
async fn a_connection_left_halfway_is_lent_to_no_other() {
    let peer = PostgresPeer::start().await;
    let pool = pool_on(DatabaseConfig {
        max_connections: 1,
        ..peer.config()
    });
    let mut lease = pool.lease().await.expect("a connection");
    lease.run(&Statement::begin()).await.expect("it opens");
    drop(lease);

    let mut lease = pool.lease().await.expect("its place is free");
    assert_eq!(peer.accepted(), 2);
    peer.script(|script| script.replies = vec![(TEXT, Reply::Silent)]);
    let halfway = tokio::time::timeout(Duration::from_millis(50), lease.run(&READ)).await;
    halfway.expect_err("nothing answers it");
    drop(lease);
    pool.lease().await.expect("its place is free");
    assert_eq!(peer.accepted(), 3);
}

/// Nobody is left who knows whether its transaction is open.
#[tokio::test]
async fn a_connection_whose_transaction_was_cut_as_it_opened_or_ended_is_used_no_more() {
    let clock = StillClock::hold();
    for (cut, text) in [
        (Statement::begin(), "BEGIN"),
        (Statement::commit(), "COMMIT"),
        (Statement::rollback(), "ROLLBACK"),
    ] {
        let peer = PostgresPeer::start().await;
        let late = Reply::Late(Duration::from_secs(2));
        peer.script(|script| script.replies = vec![(text, late)]);
        let pool = peer.pool();
        let used = {
            let pool = pool.clone();
            tokio::spawn(async move {
                let mut lease = pool.lease().await.expect("a connection");
                if text != "BEGIN" {
                    lease.run(&Statement::begin()).await.expect("it opens");
                }
                let halfway = tokio::time::timeout(Duration::from_secs(1), lease.run(&cut)).await;
                halfway.expect_err("it takes two");
                lease.run(&READ).await.map_err(|met| met.class())
            })
        };
        clock.until(|| sent(&peer, text) > 0).await;
        clock.advance_until(|| used.is_finished()).await;
        let used = used.await.expect("it ends");
        assert_eq!(used, Err(ErrorClass::ConnectionLost), "{text}");
        assert_eq!(sent(&peer, TEXT), 0, "{text}");
        pool.lease().await.expect("its place is free");
        assert_eq!(peer.accepted(), 2, "{text}");
    }
}
