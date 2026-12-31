//! Covers `src/unit_of_work.rs` and `src/unit_transaction.rs`: what a unit answers where the server
//! says nothing of how its transaction ended, refuses its end or opens none, and what it leaves to
//! the pool.

use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::join_all;
use futures_util::poll;
use nest_rs_core::__private::find_in_chain;
use nest_rs_core::operation_log::{Kind, Unit};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    DatabaseConfig, DatabasePool, DatabaseUnitOfWork, EngineError, ErrorClass, Lease, Pooler,
    Statement, UnitTurn, readable_rows, run_unit_bounded, with_executor,
};
use nest_rs_database::{
    AtomicBlock, AtomicError, Executor, ExecutorScope, HeldPool, Holds, OutboxKept,
    TransactionPolicy, UnhonouredError, UnitOfWork, UnitSpec, after_commit, atomic,
    current_executor, run_unit,
};
use nest_rs_testing::LogCapture;
use tokio::sync::{Notify, oneshot};
use tokio::time::{Instant, timeout};

use crate::postgres_peer::{MARKED, PostgresPeer, Refusal, Reply, pool_on};
use nest_rs_testing::__private::StillClock;

const MESSAGE: Unit =
    nest_rs_core::__private::declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message");
const INSERT: Statement =
    Statement::write("INSERT", Some("notes"), "INSERT INTO notes DEFAULT VALUES");
const ASKED: Statement = Statement::read("SELECT", None, "SELECT 1");

/// What a unit on `pool` answers, `body` saying whether it succeeds.
pub(crate) async fn unit(
    pool: DatabasePool,
    policy: TransactionPolicy,
    body: impl Future<Output = bool> + Send,
) -> Result<bool, UnhonouredError> {
    let spec = UnitSpec::new(MESSAGE, ExecutorScope::Request, policy);
    run(pool, spec, body).await
}

async fn run(
    pool: DatabasePool,
    spec: UnitSpec,
    body: impl Future<Output = bool> + Send,
) -> Result<bool, UnhonouredError> {
    let binding: Arc<dyn UnitOfWork> = Arc::new(DatabaseUnitOfWork::new(pool));
    let body = async { Ok(body.await) };
    run_unit(Some(&binding), spec, body, |ok| matches!(ok, Ok(true)), Err).await
}

pub(crate) async fn write() {
    let mut turn = UnitTurn::to_write().await.expect("a unit runs here");
    let lease = turn.lease().await.expect("a server that answers");
    lease.run(&INSERT).await.expect("a server that answers");
    turn.keep();
}

/// A write in a transaction of its own, where its unit has none.
pub(crate) async fn write_alone() -> Result<(), EngineError> {
    let mut turn = UnitTurn::to_write().await?;
    let work = async |lease: &mut Lease| lease.run(&INSERT).await.map(drop);
    turn.lease().await?.in_transaction(work).await?;
    turn.keep();
    Ok(())
}

/// Whether `peer` was sent `statement`.
pub(crate) fn sent(peer: &PostgresPeer, statement: &str) -> bool {
    let heard = peer.heard();
    heard
        .iter()
        .any(|on| on.queries.iter().any(|sent| sent.ends_with(statement)))
}

/// What a unit that writes answers, saying of itself whether it `succeeds`, where the server
/// meets the end of its transaction with `reply`.
async fn ended(
    clock: &StillClock,
    succeeds: bool,
    end: &'static str,
    reply: Reply,
) -> Result<bool, UnhonouredError> {
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.replies = vec![(end, reply)]);
    let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, async move {
        write().await;
        succeeds
    }));
    clock.until(|| sent(&peer, end)).await;
    clock.advance_until(|| unit.is_finished()).await;
    let ended = unit.await.expect("a unit that ends");
    // Past every wait: what is said later is said too.
    clock.advance(peer.config().statement_timeout).await;
    ended
}

#[tokio::test]
async fn a_commit_nothing_answers_is_in_doubt_and_said_once() {
    let clock = StillClock::hold();
    for reply in [Reply::Lost, Reply::Silent, Reply::Bodiless] {
        let logs = LogCapture::install();
        let answer = ended(&clock, true, "COMMIT", reply).await;
        assert_eq!(answer, Err(UnhonouredError::IN_DOUBT));
        let said = logs.events_at(tracing::Level::ERROR);
        let said: Vec<_> = said.iter().filter(|line| line.target == ORM).collect();
        assert_eq!(said.len(), 1, "{said:#?}");
        assert_eq!(said[0].field("outcome").as_deref(), Some("in_doubt"));
        assert_eq!(said[0].field("transport").as_deref(), Some("ws"));
    }
}

/// Nothing it did can stand, so it is worth another run.
#[tokio::test]
async fn a_unit_that_only_read_is_worth_another_run_where_its_commit_is_lost() {
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.replies = vec![("COMMIT", Reply::Lost)]);
    let read = unit(peer.pool(), TransactionPolicy::PerUnit, async {
        asked().await.is_ok()
    });
    assert!(read.await.is_err_and(|why| why.retryable));
}

#[tokio::test]
async fn a_rollback_nothing_answers_lets_the_failure_stand() {
    let (clock, logs) = (StillClock::hold(), LogCapture::install());
    let answer = ended(&clock, false, "ROLLBACK", Reply::Silent).await;
    assert_eq!(answer, Ok(false));
    assert!(logs.events_at(tracing::Level::ERROR).is_empty());
    logs.expect_one(
        ORM,
        "transaction rolled back by closing its connection; nothing it wrote stands",
    );
}

/// Refused under a code it is not made, but where a pooler answers for the server it lost.
#[tokio::test]
async fn a_commit_the_server_refuses_fails_its_unit_and_quotes_nothing() {
    let (clock, logs) = (StillClock::hold(), LogCapture::install());
    let not_committed = "transaction commit failed";
    for (refusal, code, retryable, said) in [
        (
            Refusal::error("40001"),
            "40001",
            true,
            "serialization conflict at commit",
        ),
        (Refusal::error("23505"), "23505", false, not_committed),
        (
            Refusal::fatal("57P01", MARKED),
            "57P01",
            true,
            not_committed,
        ),
    ] {
        let why = ended(&clock, true, "COMMIT", Reply::Refused(refusal)).await;
        assert_eq!(why.expect_err(code).retryable, retryable, "{code}");
        let said = logs
            .find(ORM, said)
            .pop()
            .and_then(|line| line.field("error"));
        assert!(said.is_some_and(|error| error.contains(code)), "{code}");
    }
    let peer = PostgresPeer::start().await;
    let refused = Reply::Refused(Refusal::fatal("57P01", MARKED));
    peer.script(|script| script.replies = vec![("COMMIT", refused)]);
    let through = pool_on(DatabaseConfig {
        pooler: Some(Pooler::Transaction),
        ..peer.config()
    });
    let pooled = unit(through, TransactionPolicy::PerUnit, async {
        write().await;
        true
    });
    assert_eq!(pooled.await, Err(UnhonouredError::IN_DOUBT));
    assert!(!format!("{:?}", logs.events()).contains(MARKED));
}

/// What a write is told, and its unit, as its commit meets `reply`; and how many
/// connections the pool opened once it lent the next one.
async fn told(
    writes: Writes,
    pooler: Option<Pooler>,
    reply: Reply,
) -> (Result<(), ErrorClass>, usize) {
    let peer = PostgresPeer::start().await;
    peer.script(|script| script.replies = vec![("COMMIT", reply)]);
    let pool = pool_on(DatabaseConfig {
        pooler,
        ..peer.config()
    });
    let policy = match writes {
        Writes::Unit => TransactionPolicy::PerUnit,
        Writes::Block | Writes::Alone => TransactionPolicy::Pool,
    };
    let mut told = Ok(());
    let ended = unit(pool.clone(), policy, async {
        match writes {
            Writes::Unit => write().await,
            Writes::Alone => told = write_alone().await.map_err(|met| met.class()),
            Writes::Block => {
                let block = atomic(async {
                    write().await;
                    Ok::<_, AtomicError>(())
                });
                told = block.await.map_err(|met| match met {
                    AtomicError::Database(met) => met
                        .downcast_ref()
                        .map_or(ErrorClass::InDoubt, EngineError::class),
                    met => panic!("{met}"),
                });
            }
        }
        true
    });
    match (writes, ended.await) {
        (Writes::Unit, Err(UnhonouredError::IN_DOUBT)) => told = Err(ErrorClass::InDoubt),
        // It says of a refusal whether another run may pass.
        (Writes::Unit, Err(why)) if why.retryable => told = Err(ErrorClass::Conflict),
        (Writes::Unit, Err(_)) => told = Err(ErrorClass::Refused),
        (_, ended) => assert_eq!(ended, Ok(true)),
    }
    // Lent as it stands: nothing is asked of a connection used a moment ago.
    pool.lease().await.expect("a connection");
    (told, peer.accepted())
}

#[derive(Clone, Copy, Debug)]
enum Writes {
    Unit,
    Block,
    Alone,
}

/// A server that ends a session, or cancels, holds it until the next line it logs, which it may
/// write once the `COMMIT` is done: what it completed says what it kept, and not its code.
#[tokio::test]
async fn a_commit_is_judged_by_the_commands_the_server_completed_and_never_by_a_code() {
    use ErrorClass::{Conflict, ConnectionLost, InDoubt, Refused};
    let ended = || Refusal::fatal("57P01", MARKED);
    let panicked = || Refusal::panic("58030");
    let pooler = Some(Pooler::Transaction);
    let refusals = [
        // Both: it was made, and its connection is lent to no other.
        (ended().past(2), None, Ok(()), 2),
        (Refusal::error("57014").past(2), None, Ok(()), 2),
        (ended().past(2), pooler, Ok(()), 2),
        // The savepoint alone.
        (Refusal::error("40001").past(1), None, Err(Conflict), 1),
        (Refusal::error("40001").past(1), pooler, Err(Conflict), 1),
        (ended().past(1), None, Err(ConnectionLost), 2),
        (ended().past(1), pooler, Err(InDoubt), 2),
        // Neither: its transaction stands, and closes with its connection.
        (Refusal::error("53200").past(0), None, Err(Refused), 2),
        (Refusal::error("53200").past(0), pooler, Err(Refused), 2),
        // The server sends what it completed at once, so a pooler that lost it was told neither.
        (ended().past(0), pooler, Err(InDoubt), 2),
        // The server goes down, and what its log holds as it comes back says whether it was made.
        (panicked().past(1), None, Err(InDoubt), 2),
        (panicked().past(1), pooler, Err(InDoubt), 2),
        (panicked().past(0), None, Err(InDoubt), 2),
        (panicked().past(2), None, Ok(()), 2),
    ];
    let refusals = refusals.map(|(met, pooler, told, opened)| {
        let met = Reply::Refused(met);
        (met, pooler, told, opened)
    });
    // Nothing is refused, and nothing says that the last of them was done.
    let short = [0, 1].map(|done| (Reply::Short(done), None, Err(InDoubt), 2));
    for (reply, pooler, met, opened) in refusals.into_iter().chain(short) {
        for writes in [Writes::Unit, Writes::Block, Writes::Alone] {
            let (told, accepted) = told(writes, pooler, reply.clone()).await;
            let met = match writes {
                Writes::Unit if met == Err(ConnectionLost) => Err(Conflict),
                _ => met,
            };
            assert_eq!((told, accepted), (met, opened), "{writes:?}, {reply:?}");
        }
    }
}

/// What `ASKED` answers in the unit running here.
pub(crate) async fn asked() -> Result<u64, EngineError> {
    let mut turn = UnitTurn::to_read().await?;
    turn.lease().await?.run(&ASKED).await
}

/// A read its caller gave up on is waited for, then the end of its transaction, each within what
/// a statement may take.
#[tokio::test]
async fn a_unit_answers_how_its_transaction_ended_however_long_each_wait() {
    let clock = StillClock::hold();
    let late = || Reply::Late(Duration::from_secs(14));
    for (succeeds, end) in [(true, "COMMIT"), (false, "ROLLBACK")] {
        let (logs, peer) = (LogCapture::install(), PostgresPeer::start().await);
        peer.script(|script| script.replies = vec![("SELECT 1", late()), (end, late())]);
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, async move {
            let read = timeout(Duration::from_secs(1), asked()).await;
            read.expect_err("it takes longer");
            succeeds
        }));
        clock.until(|| sent(&peer, "SELECT 1")).await;
        clock.advance_until(|| unit.is_finished()).await;
        assert_eq!(unit.await.expect("a unit that ends"), Ok(succeeds));
        assert!(logs.events_at(tracing::Level::ERROR).is_empty());
    }
}

/// Nothing of it was sent, so nothing is undone: not its unit's transaction, nor its block's, nor
/// what either is opened in.
#[tokio::test]
async fn a_write_cut_while_it_waits_condemns_nothing() {
    let clock = StillClock::hold();
    for nested in [false, true] {
        let peer = PostgresPeer::start().await;
        let pool = pool_on(DatabaseConfig {
            max_connections: 1,
            ..peer.config()
        });
        // The unit's own waits for a connection, and its block's for the turn of its unit.
        let lent = match nested {
            false => Some(pool.lease().await.expect("a connection")),
            true => None,
        };
        let unit = tokio::spawn(unit(pool, TransactionPolicy::PerUnit, async move {
            let cut = async || {
                let cut = timeout(Duration::from_secs(1), write_alone()).await;
                cut.expect_err("it waits");
            };
            if !nested {
                cut().await;
                drop(lent);
                return true;
            }
            let kept = UnitTurn::to_read().await.expect("a unit runs here");
            let block = atomic(async {
                cut().await;
                drop(kept);
                Ok::<_, AtomicError>(())
            });
            block.await.expect("it sent nothing");
            true
        }));
        clock.advance_until(|| unit.is_finished()).await;
        assert_eq!(unit.await.expect("a unit that ends"), Ok(true), "{nested}");
    }
}

/// The one it waits for is a read its caller gave up on, which the server still answers.
#[tokio::test]
async fn a_write_cut_while_an_earlier_read_ends_condemns_nothing() {
    let clock = StillClock::hold();
    for nested in [false, true] {
        let peer = PostgresPeer::start().await;
        let late = Reply::Late(Duration::from_secs(10));
        peer.script(|script| script.replies = vec![("SELECT 1", late)]);
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, async move {
            let cut = async || {
                for cut in [
                    timeout(Duration::from_secs(1), asked()).await.map(drop),
                    timeout(Duration::from_secs(1), write_alone())
                        .await
                        .map(drop),
                ] {
                    cut.expect_err("the server is late");
                }
            };
            if nested {
                let block = atomic(async {
                    cut().await;
                    Ok::<_, AtomicError>(())
                });
                block
                    .await
                    .expect("the read is answered, and no write was sent");
            } else {
                cut().await;
            }
            write_alone().await.is_ok()
        }));
        clock.until(|| sent(&peer, "SELECT 1")).await;
        clock.advance_until(|| unit.is_finished()).await;
        assert_eq!(unit.await.expect("a unit that ends"), Ok(true), "{nested}");
        let heard = peer.heard();
        let queries = heard.iter().flat_map(|on| &on.queries);
        assert_eq!(queries.filter(|sent| sent.starts_with("INSERT")).count(), 1);
    }
}

/// What holds the turn may be kept by the very caller that asks.
#[tokio::test]
async fn a_statement_whose_turn_does_not_come_is_refused_unsent_and_undoes_nothing() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let waits = peer.config().statement_timeout + Duration::from_secs(1);
    let (told, mut refused) = oneshot::channel();
    let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, async move {
        let kept = UnitTurn::to_read().await.expect("a unit runs here");
        let began = Instant::now();
        let refused = asked().await.expect_err("its turn is kept");
        assert_eq!(refused.class(), ErrorClass::NoTurn);
        assert!(refused.to_string().contains("without being awaited"));
        assert!(began.elapsed() <= waits + Duration::from_millis(5));
        // Its block neither, nor one in that, which undoes nothing of either.
        let refused = async || {
            let refused = write_alone().await.expect_err("its turn is kept");
            assert_eq!(refused.class(), ErrorClass::NoTurn);
        };
        let block = atomic(async {
            refused().await;
            let nested = atomic(async {
                refused().await;
                Ok::<_, AtomicError>(())
            });
            nested.await.expect("it sent nothing");
            Ok::<_, AtomicError>(())
        });
        block.await.expect("it sent nothing");
        drop(kept);
        told.send(()).expect("it is waited for");
        write().await;
        true
    }));
    clock.advance_until(|| refused.try_recv().is_ok()).await;
    clock.until(|| unit.is_finished()).await;
    assert_eq!(unit.await.expect("a unit that ends"), Ok(true));
    assert!(sent(&peer, "COMMIT"));
    assert!(!sent(&peer, "SELECT 1"));
}

/// Each waits for the one before it, and none for a turn that one statement keeps too long.
#[tokio::test]
async fn statements_sent_beside_one_another_each_have_their_turn_however_many() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let late = Reply::Late(Duration::from_secs(10));
    peer.script(|script| script.replies = vec![("SELECT 1", late)]);
    let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, async {
        let beside = join_all((0..6).map(|_| asked()));
        beside.await.iter().all(Result::is_ok)
    }));
    clock.until(|| sent(&peer, "SELECT 1")).await;
    clock.advance_until(|| unit.is_finished()).await;
    assert_eq!(unit.await.expect("a unit that ends"), Ok(true));
}

/// What a task it left running has in flight holds its turn.
#[tokio::test]
async fn a_unit_a_handle_outlives_is_answered_at_once_and_rolled_back_as_its_turn_comes() {
    let (clock, logs) = (StillClock::hold(), LogCapture::install());
    let peer = PostgresPeer::start().await;
    let late = Reply::Late(Duration::from_secs(10));
    peer.script(|script| script.replies = vec![("SELECT 1", late)]);
    let (asking, began) = (Arc::new(Notify::new()), Instant::now());
    let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, {
        let asking = Arc::clone(&asking);
        async move {
            write().await;
            let executor = current_executor().expect("the unit's");
            tokio::spawn(with_executor(executor, async move {
                let mut asked = pin!(asked());
                assert!(poll!(asked.as_mut()).is_pending());
                asking.notify_one();
                asked.await.expect("a read that answers late");
            }));
            true
        }
    }));
    asking.notified().await;
    let answer = unit.await.expect("a unit that ends");
    assert!(answer.is_err_and(|why| !why.retryable));
    assert_eq!(began.elapsed(), Duration::ZERO, "it waited for the task");
    assert!(!sent(&peer, "ROLLBACK"));
    clock.advance_until(|| sent(&peer, "ROLLBACK")).await;
    let said = "executor escaped into a spawned task";
    clock.until(|| !logs.find(ORM, said).is_empty()).await;
    assert!(!sent(&peer, "COMMIT"));
}

/// What the server undid by itself may stand on another run, and what it refused is refused again.
#[tokio::test]
async fn a_unit_that_swallowed_a_failure_says_whether_another_run_may_pass() {
    let clock = StillClock::hold();
    for (met, reply, retryable) in [
        ("a connection lost", Reply::Lost, true),
        ("no answer", Reply::Silent, true),
        (
            "a session ended",
            Reply::Refused(Refusal::fatal("57P01", "terminating")),
            true,
        ),
        ("a deadlock", Reply::Refused(Refusal::error("40P01")), true),
        ("a refusal", Reply::Refused(Refusal::error("42501")), false),
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![("SELECT 1", reply)]);
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, async {
            asked().await.is_err()
        }));
        clock.until(|| sent(&peer, "SELECT 1")).await;
        clock.advance_until(|| unit.is_finished()).await;
        let why = unit.await.expect("a unit that ends").expect_err(met);
        assert_eq!(why.retryable, retryable, "{met}");
        assert!(!sent(&peer, "COMMIT"), "{met}");
    }
}

/// What its transaction met of another, if anything, in the words of its error.
async fn conflict() -> Option<String> {
    let met = UnitTurn::conflict().await?;
    assert_eq!(met.class(), ErrorClass::Conflict);
    Some(met.to_string())
}

/// Whether the server says it or a write finds it, and whoever reads the error of either.
#[tokio::test]
async fn a_conflict_is_told_until_another_block_opens() {
    let peer = PostgresPeer::start().await;
    peer.script(|script| {
        let deadlock = Reply::Refused(Refusal::error("40P01"));
        script.replies = vec![("SELECT 1", deadlock)];
    });
    let told = unit(peer.pool(), TransactionPolicy::PerUnit, async {
        assert_eq!(conflict().await, None, "nothing was sent");
        write().await;
        assert_eq!(conflict().await, None, "nothing was met");
        let undone = atomic(async {
            assert!(asked().await.is_err());
            let met = conflict().await.expect("the server's word");
            assert!(met.contains("40P01"), "{met}");
            Err::<(), _>(AtomicError::Escaped)
        });
        assert!(undone.await.is_err());
        assert!(conflict().await.is_some(), "no other block opened");
        let undone = atomic(async {
            assert_eq!(conflict().await, None, "another block opened");
            let mut turn = UnitTurn::to_read().await.expect("a unit runs here");
            let met = turn
                .lease()
                .await
                .expect("a connection")
                .lost("the row is gone");
            assert_eq!(met.class(), ErrorClass::Conflict);
            drop(turn);
            assert_eq!(conflict().await, Some(met.to_string()));
            Err::<(), _>(AtomicError::Escaped)
        });
        undone.await.is_err()
    });
    assert_eq!(told.await, Ok(true));
    let on_the_pool = unit(peer.pool(), TransactionPolicy::Pool, async {
        asked().await.is_err() && conflict().await.is_none()
    });
    assert_eq!(on_the_pool.await, Ok(true));
}

/// It would be undone with the block it was sent beside.
#[tokio::test]
async fn a_write_beside_a_block_waits_for_the_block_to_settle() {
    let peer = PostgresPeer::start().await;
    let both = unit(peer.pool(), TransactionPolicy::PerUnit, async {
        let undone = atomic(async {
            write().await;
            Err::<(), _>(AtomicError::Escaped)
        });
        let (undone, ()) = tokio::join!(undone, write());
        undone.is_err()
    });
    assert_eq!(both.await, Ok(true));
    let heard = peer.heard();
    let [heard] = &heard[..] else {
        panic!("one connection: {heard:?}");
    };
    let first = heard.queries.iter().position(|sent| sent == "BEGIN");
    let told = heard.queries[first.expect("a transaction")..].iter();
    let told: Vec<&str> = told
        .filter_map(|sent| match sent.ends_with("COMMIT") {
            true => Some("COMMIT"),
            false => sent.split(' ').next(),
        })
        .collect();
    assert_eq!(
        told,
        [
            "BEGIN",
            "SAVEPOINT",
            "INSERT",
            "ROLLBACK",
            "INSERT",
            "COMMIT"
        ]
    );
}

/// The server neither let the block go nor undid it: nothing says what of it stands.
#[tokio::test]
async fn a_block_the_server_does_not_settle_leaves_what_it_sits_in_able_only_to_roll_back() {
    async fn block(kept: bool) -> Result<(), AtomicError> {
        let work = async {
            write().await;
            kept.then_some(()).ok_or(AtomicError::Escaped)
        };
        atomic(work).await
    }
    for (kept, first, second) in [
        (
            true,
            "RELEASE SAVEPOINT nestrs_atomic_1",
            "RELEASE SAVEPOINT nestrs_atomic_2",
        ),
        (
            false,
            "ROLLBACK TO SAVEPOINT nestrs_atomic_1",
            "ROLLBACK TO SAVEPOINT nestrs_atomic_2",
        ),
    ] {
        let (logs, peer) = (LogCapture::install(), PostgresPeer::start().await);
        let refusing = |end| {
            let refused = Reply::Refused(Refusal::error("XX000"));
            peer.script(|script| script.replies = vec![(end, refused)]);
        };
        refusing(second);
        let nested = unit(peer.pool(), TransactionPolicy::PerUnit, async {
            let around = atomic(async {
                assert!(block(kept).await.is_err());
                Ok::<_, AtomicError>(())
            });
            matches!(
                around.await,
                Err(AtomicError::Poisoned { retryable: false })
            )
        });
        assert_eq!(nested.await, Ok(true), "its unit goes on");
        assert!(sent(&peer, "COMMIT"));
        logs.expect_one(
            ORM,
            "an atomic block's savepoint could not be settled; the block it is nested in can \
             only roll back",
        );

        let (logs, peer) = (LogCapture::install(), PostgresPeer::start().await);
        let refused = Reply::Refused(Refusal::error("XX000"));
        peer.script(|script| script.replies = vec![(first, refused)]);
        let alone = unit(peer.pool(), TransactionPolicy::PerUnit, async {
            block(kept).await.is_err()
        });
        assert!(alone.await.is_err_and(|why| !why.retryable));
        assert!(!sent(&peer, "COMMIT"));
        logs.expect_one(
            ORM,
            "an atomic block's savepoint could not be settled; its unit cannot commit",
        );
    }
}

/// A caller giving up on a block as it settles drops the settle with it, and what the block held.
#[tokio::test]
async fn a_block_cut_as_it_settles_says_that_what_it_held_is_discarded() {
    const RELEASE: &str = "RELEASE SAVEPOINT nestrs_atomic_1";
    let clock = StillClock::hold();
    for keeps_its_turn in [false, true] {
        let (logs, peer) = (LogCapture::install(), PostgresPeer::start().await);
        let late = Reply::Late(Duration::from_secs(2));
        peer.script(|script| script.replies = vec![(RELEASE, late)]);
        let (told, mut settles) = oneshot::channel();
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::PerUnit, async move {
            let mut kept = None;
            let block = atomic(async {
                write().await;
                after_commit(async { panic!("it was never kept") }).await;
                if keeps_its_turn {
                    kept = Some(UnitTurn::to_read().await.expect("a unit runs here"));
                }
                told.send(()).expect("it is waited for");
                Ok::<_, AtomicError>(())
            });
            let cut = timeout(Duration::from_secs(1), block).await;
            cut.expect_err("it takes two");
            false
        }));
        clock.until(|| settles.try_recv().is_ok()).await;
        clock.until(|| keeps_its_turn || sent(&peer, RELEASE)).await;
        clock.advance_until(|| unit.is_finished()).await;
        assert_eq!(unit.await.expect("a unit that ends"), Ok(false));
        let said = "after-commit work discarded: the boundary committed nothing";
        let discarded = logs.expect_one(ORM, said).field("discarded");
        assert_eq!(discarded.as_deref(), Some("1"), "{keeps_its_turn}");
    }
}

/// Everything it holds is undone as the connection goes, and another run may be answered.
#[tokio::test]
async fn a_connection_lost_as_a_block_settles_is_worth_another_run() {
    for (kept, end) in [
        (true, "RELEASE SAVEPOINT nestrs_atomic_1"),
        (false, "ROLLBACK TO SAVEPOINT nestrs_atomic_1"),
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![(end, Reply::Lost)]);
        let unit = unit(peer.pool(), TransactionPolicy::PerUnit, async {
            let block = atomic(async {
                write().await;
                kept.then_some(()).ok_or(AtomicError::Escaped)
            });
            block.await.is_err()
        });
        assert!(unit.await.is_err_and(|why| why.retryable), "{end}");
    }
}

/// Neither its unit's deadline, which it may be answered past, nor a caller gone cuts a commit, or
/// what it held, which may still ask the pool for a connection as it closes.
#[tokio::test]
async fn a_pool_closes_once_a_commit_and_all_it_held_have_ended() {
    let (clock, logs) = (StillClock::hold(), LogCapture::install());
    for bounded in [true, false] {
        let peer = PostgresPeer::start().await;
        if bounded {
            let late = Reply::Late(Duration::from_secs(2));
            peer.script(|script| script.replies = vec![("COMMIT", late)]);
        }
        let (pool, closing) = (peer.pool(), Arc::new(Notify::new()));
        let (answer, answered) = oneshot::channel();
        let held = {
            let (pool, closing) = (pool.clone(), Arc::clone(&closing));
            async move {
                closing.notified().await;
                let _heard = answer.send(pool.lease().await.map(drop));
            }
        };
        let spec = UnitSpec::new(MESSAGE, ExecutorScope::Request, TransactionPolicy::PerUnit);
        let deadline = Instant::now() + Duration::from_secs(1);
        let spec = if bounded {
            spec.with_deadline(deadline)
        } else {
            spec
        };
        let unit = tokio::spawn(run(pool.clone(), spec, async {
            write().await;
            after_commit(async { panic!("the first of what it held") }).await;
            after_commit(held).await;
            true
        }));
        clock.until(|| sent(&peer, "COMMIT")).await;
        if bounded {
            clock.advance_until(|| unit.is_finished()).await;
            assert_eq!(unit.await.expect("a unit that ends"), Ok(true));
        } else {
            unit.abort();
        }
        let mut closed = pin!(pool.close());
        assert!(poll!(closed.as_mut()).is_pending());
        closing.notify_one();
        closed.await;
        let lent = answered.await.expect("it ran");
        lent.expect("a pool closing under what a commit held still lends");
    }
    let panicked = "after-commit work panicked; the transaction had already committed";
    assert_eq!(logs.find(ORM, panicked).len(), 2);
    logs.expect_one(ORM, "after-commit work outlived the time its caller had");
}

/// A block that is a transaction of its own: nothing says whether what it wrote stands, so nothing
/// runs again over it.
#[tokio::test]
async fn a_blocks_own_commit_nothing_answers_is_in_doubt_and_said_once() {
    let clock = StillClock::hold();
    for (reply, in_doubt) in [
        (Reply::Lost, true),
        (Reply::Silent, true),
        (Reply::Refused(Refusal::error("23505")), false),
    ] {
        let (logs, peer) = (LogCapture::install(), PostgresPeer::start().await);
        peer.script(|script| script.replies = vec![("COMMIT", reply)]);
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
            let block = atomic(async {
                write().await;
                Ok::<_, AtomicError>(())
            });
            let met = block.await.expect_err("nothing vouches for it");
            let why = find_in_chain::<UnhonouredError>(&met);
            assert_eq!(why == Some(&UnhonouredError::IN_DOUBT), in_doubt);
            false
        }));
        clock.until(|| sent(&peer, "COMMIT")).await;
        clock.advance_until(|| unit.is_finished()).await;
        let answer = unit.await.expect("a unit that ends");
        assert_eq!(answer == Err(UnhonouredError::IN_DOUBT), in_doubt);
        let said = match in_doubt {
            true => "the transaction's commit was not answered; its writes may have landed",
            false => "transaction commit failed",
        };
        let said = logs.expect_one(ORM, said).field("transport");
        assert_eq!(said.as_deref(), Some("atomic"));
        let lines = logs.events_at(tracing::Level::ERROR);
        let lines = lines.iter().filter(|line| line.target == ORM);
        assert_eq!(lines.count(), 1, "its unit says it no second time");
    }
}

#[tokio::test]
async fn a_lone_writes_commit_nothing_answers_is_in_doubt_and_said_once() {
    let clock = StillClock::hold();
    for (reply, in_doubt) in [
        (Reply::Lost, true),
        (Reply::Silent, true),
        (Reply::Refused(Refusal::error("40001")), false),
    ] {
        let (logs, peer) = (LogCapture::install(), PostgresPeer::start().await);
        peer.script(|script| script.replies = vec![("COMMIT", reply)]);
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
            let met = write_alone().await.expect_err("nothing vouches for it");
            let why = find_in_chain::<UnhonouredError>(&met);
            assert_eq!(why == Some(&UnhonouredError::IN_DOUBT), in_doubt);
            assert_eq!(met.class().may_clear(), !in_doubt);
            false
        }));
        clock.until(|| sent(&peer, "COMMIT")).await;
        clock.advance_until(|| unit.is_finished()).await;
        let answer = unit.await.expect("a unit that ends");
        assert_eq!(answer == Err(UnhonouredError::IN_DOUBT), in_doubt);
        let lines = logs.events_at(tracing::Level::ERROR);
        let lines = lines.iter().filter(|line| line.target == ORM);
        let transports: Vec<_> = lines.map(|line| line.field("transport")).collect();
        let said = [Some("write".to_owned())];
        assert_eq!(transports, if in_doubt { &said[..] } else { &[] });
    }
}

#[tokio::test]
async fn a_unit_on_the_pool_cut_as_a_write_of_its_commits_is_in_doubt() {
    let clock = StillClock::hold();
    for (cut_at, answer) in [
        ("COMMIT", Err(UnhonouredError::IN_DOUBT)),
        // Nothing asked for it to be kept.
        ("INSERT INTO notes DEFAULT VALUES", Ok(false)),
    ] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![(cut_at, Reply::Silent)]);
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
            let answered = timeout(Duration::from_secs(1), write_alone()).await;
            answered.expect_err("nothing answers it");
            false
        }));
        clock.until(|| sent(&peer, cut_at)).await;
        clock.advance_until(|| unit.is_finished()).await;
        assert_eq!(unit.await.expect("a unit that ends"), answer);
    }
}

#[tokio::test]
async fn what_a_block_of_its_own_held_runs_though_its_caller_is_cut_as_it_commits() {
    let clock = StillClock::hold();
    let peer = PostgresPeer::start().await;
    let late = Reply::Late(Duration::from_secs(2));
    peer.script(|script| script.replies = vec![("COMMIT", late)]);
    let (ran, mut runs) = oneshot::channel();
    let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
        let block = atomic(async {
            write().await;
            let _heard = after_commit(async { ran.send(()).expect("it is waited for") }).await;
            Ok::<_, AtomicError>(())
        });
        let answered = timeout(Duration::from_secs(1), block).await;
        answered.expect_err("it takes two");
        true
    }));
    clock.until(|| sent(&peer, "COMMIT")).await;
    clock.advance_until(|| unit.is_finished()).await;
    assert_eq!(unit.await.expect("a unit that ends"), Ok(true));
    clock.advance_until(|| runs.try_recv().is_ok()).await;
}

#[tokio::test]
async fn a_unit_on_the_pool_cut_as_a_block_of_its_commits_is_in_doubt() {
    let (clock, logs) = (StillClock::hold(), LogCapture::install());
    // One that succeeds all the same answers for what it chose not to wait for.
    for (succeeds, answer) in [(false, Err(UnhonouredError::IN_DOUBT)), (true, Ok(true))] {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![("COMMIT", Reply::Silent)]);
        let unit = tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
            let unit = readable_rows().expect("a unit runs here");
            unit.keep_asked(crate::unit::asked("opened"), false);
            let block = atomic(async {
                write().await;
                let learnt = readable_rows().expect("a block runs here");
                learnt.keep_asked(crate::unit::asked("opened"), true);
                learnt.keep_asked(crate::unit::asked("closed"), false);
                Ok::<_, AtomicError>(())
            });
            let answered = timeout(Duration::from_secs(1), block).await;
            answered.expect_err("nothing answers it");
            // Kept or not, nobody knows: neither row is shown.
            for refused in ["opened", "closed"] {
                assert!(unit.refuses(&crate::unit::asked(refused)), "{refused}");
            }
            succeeds
        }));
        clock.until(|| sent(&peer, "COMMIT")).await;
        clock.advance_until(|| unit.is_finished()).await;
        assert_eq!(unit.await.expect("a unit that ends"), answer);
        logs.expect_one(
            ORM,
            "the unit failed over a commit it saw no answer to; its writes may have landed",
        );
    }
}

/// A body that gives up on its block itself is not told what the block did, which stands: its unit
/// failing then is in doubt, whether the block wrote or held work alone.
#[tokio::test]
async fn a_unit_that_gave_up_on_its_block_is_in_doubt_until_the_block_answers() {
    #[derive(Clone, Copy, Debug)]
    enum GivenUp {
        /// Before the task that commits it was scheduled.
        AtOnce,
        /// Before it heard its answer, as at a deadline.
        Unanswered,
        /// Once it did, while what it held runs.
        Waiting,
    }

    for (writes, given_up) in [
        (true, GivenUp::Unanswered),
        (true, GivenUp::Waiting),
        (false, GivenUp::Unanswered),
        (false, GivenUp::AtOnce),
    ] {
        let peer = PostgresPeer::start().await;
        let told = unit(peer.pool(), TransactionPolicy::Pool, async move {
            let started = Arc::new(Notify::new());
            let running = Arc::clone(&started);
            let block = atomic(async {
                if writes {
                    write().await;
                }
                let held = async move {
                    running.notify_one();
                    std::future::pending::<()>().await;
                };
                after_commit(held).await;
                Ok::<_, AtomicError>(())
            });
            let mut block = pin!(block);
            match given_up {
                GivenUp::AtOnce => assert!(poll!(block.as_mut()).is_pending()),
                GivenUp::Unanswered => tokio::select! {
                    biased;
                    () = started.notified() => {}
                    settled = block => panic!("what it held never ends: {settled:?}"),
                },
                GivenUp::Waiting => tokio::select! {
                    biased;
                    settled = block => panic!("what it held never ends: {settled:?}"),
                    () = started.notified() => {}
                },
            }
            false
        });
        assert_eq!(
            told.await,
            Err(UnhonouredError::IN_DOUBT),
            "writes: {writes}, given up: {given_up:?}"
        );
    }
    let peer = PostgresPeer::start().await;
    let told = unit(peer.pool(), TransactionPolicy::Pool, async {
        let block = atomic(async {
            write().await;
            after_commit(async {}).await;
            Ok::<_, AtomicError>(())
        });
        block.await.is_err()
    });
    assert_eq!(
        told.await,
        Ok(false),
        "told of its commit, it fails as it says"
    );
}

/// A block on the pool answers what it committed as its unit's time ends, in place of being cut
/// there: a unit whose own timeout is its deadline, a job's, succeeds.
#[tokio::test]
async fn a_block_answers_as_its_units_time_ends_while_what_it_held_runs() {
    let (clock, logs) = (StillClock::hold(), LogCapture::install());
    let peer = PostgresPeer::start().await;
    let binding: Arc<dyn UnitOfWork> = Arc::new(DatabaseUnitOfWork::new(peer.pool()));
    let (ran, mut runs) = oneshot::channel();
    let started = Arc::new(Notify::new());
    let running = Arc::clone(&started);
    let unit = tokio::spawn(async move {
        run_unit_bounded(
            Some(&binding),
            UnitSpec::new(MESSAGE, ExecutorScope::Job, TransactionPolicy::Pool),
            Instant::now() + Duration::from_secs(1),
            async {
                let block = atomic(async {
                    write().await;
                    let held = async move {
                        running.notify_one();
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        ran.send(()).expect("it is waited for");
                    };
                    after_commit(held).await;
                    Ok::<_, AtomicError>("posted")
                });
                block.await.map_err(|met| met.to_string())
            },
            Result::is_ok,
            |why| Err(why.to_string()),
            || Err("the job timed out".to_owned()),
        )
        .await
    });
    started.notified().await;
    let waited = clock.advance_until(|| unit.is_finished()).await;
    assert!(waited < Duration::from_secs(3), "{waited:?}");
    assert_eq!(unit.await.expect("a unit that ends"), Ok("posted"));
    runs.try_recv().expect_err("it runs on");
    logs.expect_one(ORM, "after-commit work outlived the time its caller had");
    clock.advance_until(|| runs.try_recv().is_ok()).await;
}

/// The doubt a unit leaves is of what is around it, and of nothing beside it.
#[tokio::test]
async fn a_doubt_is_told_around_the_unit_that_left_it_and_never_beside_it() {
    let doubted = async |around: bool| {
        let peer = PostgresPeer::start().await;
        peer.script(|script| script.replies = vec![("COMMIT", Reply::Lost)]);
        let pool = peer.pool();
        let posting = || {
            unit(pool.clone(), TransactionPolicy::PerUnit, async {
                write().await;
                true
            })
        };
        if around {
            let within = async {
                let told = posting().await;
                assert_eq!(told, Err(UnhonouredError::IN_DOUBT));
                false
            };
            return unit(pool.clone(), TransactionPolicy::Pool, within).await;
        }
        let beside = unit(pool.clone(), TransactionPolicy::Pool, async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            false
        });
        let (told, beside) = tokio::join!(posting(), beside);
        assert_eq!(told, Err(UnhonouredError::IN_DOUBT));
        beside
    };
    assert_eq!(doubted(true).await, Err(UnhonouredError::IN_DOUBT));
    assert_eq!(doubted(false).await, Ok(false));
}

#[tokio::test]
async fn a_unit_whose_transaction_never_opened_answers_for_it() {
    // A pool closed under it leaves the next process its own, and a server's refusal stands.
    for closed in [true, false] {
        let logs = LogCapture::install();
        let peer = PostgresPeer::start().await;
        let refused = Reply::Refused(Refusal::error("42501"));
        peer.script(|script| script.replies = vec![("BEGIN", refused)]);
        let pool = peer.pool();
        if closed {
            pool.close().await;
        }
        let ended = unit(pool, TransactionPolicy::PerUnit, async {
            let mut turn = UnitTurn::to_read().await.expect("a unit runs here");
            assert!(turn.lease().await.is_err());
            true
        });
        let why = ended.await.expect_err("it kept nothing");
        assert_eq!(why.retryable, closed);
        logs.expect_one(
            ORM,
            "a statement failed before this boundary could open its transaction, but the \
             boundary reported success; nothing it meant to write was written",
        );
    }
}

/// The unit of another driver, whose own API alone runs on it.
struct Foreign;

impl Executor for Foreign {
    fn holds(&self) -> Holds<'_> {
        Holds::Pool(self)
    }
}

impl HeldPool for Foreign {
    fn transaction(&self) -> Arc<dyn AtomicBlock> {
        unreachable!("no block opens on it")
    }

    fn outbox(&self) -> Option<&dyn OutboxKept> {
        None
    }
}

#[tokio::test]
async fn outside_a_unit_of_the_pools_own_nothing_is_asked() {
    let logs = LogCapture::install();
    let foreign = with_executor(Arc::new(Foreign), asked());
    for (refused, why) in [
        (asked().await, "none runs here"),
        (foreign.await, "another driver's"),
    ] {
        let refused = refused.expect_err("no unit of its own runs");
        assert_eq!(refused.class(), ErrorClass::NoUnit);
        assert!(refused.to_string().contains(why), "{refused}");
    }
    let said = logs.find(ORM, "no ambient database executor");
    assert_eq!(said.len(), 2, "each is said");
}
