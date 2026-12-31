//! What a policy makes of a call whose commit is in doubt, over the framework's own ORM.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use nest_rs_core::{Problem, ToProblem, injectable, instance, module};
use nest_rs_database::{
    AtomicError, TransactionPolicy, UnhonouredError, after_commit, atomic, current_executor,
    current_unit_of_work, run_unit,
};
use nest_rs_resilience::{
    ResilienceConfig, ResilienceError, ResilienceModule, ResiliencePolicy, resilient,
};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::HeadlessApp;

use crate::postgres_peer::{PostgresPeer, Refusal, Reply};
use crate::unit_of_work::{asked, sent, unit, write, write_alone};

#[instance]
struct Ledger;

/// Every failure of the ledger's under one status, a retry's.
#[derive(Debug, thiserror::Error)]
#[error("the ledger failed")]
struct LedgerFailed(#[source] Box<dyn std::error::Error + Send + Sync>);

impl ToProblem for LedgerFailed {
    fn to_problem(&self) -> Option<Problem> {
        Some(Problem::new(503, nest_rs_core::code::UNAVAILABLE))
    }
}

#[injectable]
struct LedgerService {
    #[inject]
    ledger: Arc<ResiliencePolicy<Ledger>>,
    attempts: AtomicU32,
}

impl LedgerService {
    #[resilient(ledger, idempotent)]
    async fn post_in_a_block(&self) -> Result<(), ResilienceError<LedgerFailed>> {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        let block = atomic(async {
            write().await;
            Ok::<_, AtomicError>(())
        });
        block.await.map_err(|met| LedgerFailed(Box::new(met)))
    }

    #[resilient(ledger, idempotent)]
    async fn post_alone(&self) -> Result<(), ResilienceError<LedgerFailed>> {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        write_alone()
            .await
            .map_err(|met| LedgerFailed(Box::new(met)))
    }
}

#[module(
    // No breaker: what one call failed on decides nothing for the next.
    imports = [ResilienceModule::for_root((Ledger, ResilienceConfig {
        breaker_window: None,
        ..ResilienceConfig::default()
    }))],
    providers = [LedgerService],
)]
struct LedgerModule;

/// Run again, a call whose commit was made and whose answer was lost writes twice;
/// one the database undid is worth another run.
#[tokio::test]
async fn a_call_whose_commit_is_in_doubt_is_never_sent_again() {
    let app = HeadlessApp::builder()
        .module::<LedgerModule>()
        .build_headless()
        .await
        .expect("the policy boots");
    let service = app
        .container()
        .get::<LedgerService>()
        .expect("it is listed");
    for (reply, answer, attempts) in [
        (Reply::Lost, Err(UnhonouredError::IN_DOUBT), 1),
        (Reply::Refused(Refusal::error("40001")), Ok(false), 3),
    ] {
        for in_a_block in [true, false] {
            service.attempts.store(0, Ordering::Relaxed);
            let peer = PostgresPeer::start().await;
            peer.script(|script| script.replies = vec![("COMMIT", reply.clone())]);
            let posting = Arc::clone(&service);
            let told = unit(peer.pool(), TransactionPolicy::Pool, async move {
                match in_a_block {
                    true => posting.post_in_a_block().await.is_ok(),
                    false => posting.post_alone().await.is_ok(),
                }
            });
            assert_eq!(told.await, answer, "in a block: {in_a_block}");
            assert_eq!(service.attempts.load(Ordering::Relaxed), attempts);
        }
    }
}

/// A policy giving up each attempt past 400 ms, and the app holding it.
async fn impatient() -> (HeadlessApp, Arc<ResiliencePolicy>) {
    #[module(imports = [ResilienceModule])]
    struct Bare;

    let app = HeadlessApp::builder()
        .module::<Bare>()
        .provide(ResilienceConfig {
            timeout: Duration::from_millis(400),
            breaker_window: None,
            ..ResilienceConfig::default()
        })
        .build_headless()
        .await
        .expect("the policy boots");
    let policy = app.container().get().expect("its module built it");
    (app, policy)
}

/// Each way an attempt commits something of its own.
#[derive(Clone, Copy, Debug)]
enum Writes {
    InABlock,
    Alone,
    /// In a unit it opens, as a hook's body does.
    InAUnit,
}

impl Writes {
    async fn made(self) -> Result<(), LedgerFailed> {
        let failed = |met| LedgerFailed(met);
        match self {
            Self::InABlock => {
                let block = atomic(async {
                    write().await;
                    Ok::<_, AtomicError>(())
                });
                block.await.map_err(|met| failed(met.into()))
            }
            Self::Alone => write_alone().await.map_err(|met| failed(met.into())),
            Self::InAUnit => {
                let binding = current_unit_of_work().expect("the attempt runs in a unit");
                let spec = nest_rs_database::UnitSpec::new(
                    nest_rs_core::unit::HOOK,
                    nest_rs_database::ExecutorScope::Job,
                    TransactionPolicy::PerUnit,
                );
                let body = async {
                    write().await;
                    Ok(())
                };
                let ran = run_unit(Some(&binding), spec, body, Result::is_ok, Err).await;
                ran.map_err(|why: UnhonouredError| failed(why.into()))
            }
        }
    }
}

/// An attempt its policy's timeout cuts wrote nothing before its `COMMIT` is sent, and may have
/// once it is: one is sent again, the other is in doubt.
#[tokio::test]
async fn an_attempt_its_timeout_cuts_is_sent_again_only_where_no_commit_was() {
    let clock = StillClock::hold();
    let (_app, policy) = impatient().await;
    for writes in [Writes::InABlock, Writes::Alone, Writes::InAUnit] {
        for (cut_at, attempts, answer) in [
            ("INSERT INTO notes DEFAULT VALUES", 3, Ok(false)),
            ("COMMIT", 1, Err(UnhonouredError::IN_DOUBT)),
        ] {
            let peer = PostgresPeer::start().await;
            peer.script(|script| script.replies = vec![(cut_at, Reply::Silent)]);
            let made = Arc::new(AtomicU32::new(0));
            let unit = {
                let (policy, made) = (Arc::clone(&policy), Arc::clone(&made));
                tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
                    let posting = || {
                        made.fetch_add(1, Ordering::Relaxed);
                        writes.made()
                    };
                    let ran = policy.run_idempotent(posting).await;
                    let failed = ran.expect_err("nothing answers it");
                    let in_doubt = matches!(failed, ResilienceError::InDoubt);
                    assert_eq!(in_doubt, attempts == 1, "{failed:?}");
                    false
                }))
            };
            clock.until(|| sent(&peer, cut_at)).await;
            clock.advance_until(|| unit.is_finished()).await;
            let told = unit.await.expect("a unit that ends");
            assert_eq!(told, answer, "{writes:?} cut at {cut_at}");
            assert_eq!(made.load(Ordering::Relaxed), attempts, "{writes:?}");
        }
    }
}

/// Once its `COMMIT` was answered an attempt has its answer, whatever the work it held still does:
/// its timeout answers it, and that work runs on.
#[tokio::test]
async fn an_attempt_whose_commit_was_answered_answers_it_while_what_it_held_runs() {
    let clock = StillClock::hold();
    let (_app, policy) = impatient().await;
    let peer = PostgresPeer::start().await;
    let (made, ran) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let started = Arc::new(tokio::sync::Notify::new());
    let unit = {
        let (made, ran, started) = (Arc::clone(&made), Arc::clone(&ran), Arc::clone(&started));
        tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
            let posting = || async {
                made.fetch_add(1, Ordering::Relaxed);
                let (ran, started) = (Arc::clone(&ran), Arc::clone(&started));
                let block = atomic(async {
                    write().await;
                    let held = async move {
                        started.notify_one();
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        ran.fetch_add(1, Ordering::Relaxed);
                    };
                    after_commit(held).await;
                    Ok::<_, AtomicError>(())
                });
                block.await.map_err(|met| LedgerFailed(met.into()))
            };
            policy.run_idempotent(posting).await.is_ok()
        }))
    };
    started.notified().await;
    let waited = clock.advance_until(|| unit.is_finished()).await;
    assert!(waited < Duration::from_secs(1), "{waited:?}");
    assert_eq!(unit.await.expect("a unit that ends"), Ok(true));
    assert_eq!(made.load(Ordering::Relaxed), 1);
    assert_eq!(ran.load(Ordering::Relaxed), 0, "it runs on");
    clock
        .advance_until(|| ran.load(Ordering::Relaxed) == 1)
        .await;
}

/// How an attempt meets what its block committed, a listener of it running on.
#[derive(Clone, Copy, Debug)]
enum Meets {
    /// It gave up on the block itself.
    GivenUp,
    /// Its last poll does not reach the block.
    AmongOthers,
    /// It goes on to a call that does not answer.
    ThenACall,
    /// Its block runs beside such a call.
    BesideACall,
}

/// An attempt cut over what its block committed, whether or not the block could tell it, is not
/// sent again, and says so.
#[tokio::test]
async fn an_attempt_cut_over_what_its_block_committed_is_in_doubt() {
    use futures_util::StreamExt as _;
    use futures_util::stream::FuturesUnordered;

    let clock = StillClock::hold();
    let (_app, policy) = impatient().await;
    for meets in [
        Meets::GivenUp,
        Meets::AmongOthers,
        Meets::ThenACall,
        Meets::BesideACall,
    ] {
        let peer = PostgresPeer::start().await;
        let made = Arc::new(AtomicU32::new(0));
        let started = Arc::new(tokio::sync::Notify::new());
        let unit = {
            let (policy, made, started) =
                (Arc::clone(&policy), Arc::clone(&made), Arc::clone(&started));
            tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
                let posting = || async {
                    made.fetch_add(1, Ordering::Relaxed);
                    let started = Arc::clone(&started);
                    let block = atomic(async {
                        write().await;
                        let held = async move {
                            started.notify_one();
                            std::future::pending::<()>().await;
                        };
                        after_commit(held).await;
                        Ok::<_, AtomicError>(())
                    });
                    let call = std::future::pending::<()>();
                    match meets {
                        Meets::GivenUp => {
                            let cut = tokio::time::timeout(Duration::from_millis(200), block);
                            cut.await.expect_err("what it held never ends");
                            return Err(LedgerFailed("it gave up".into()));
                        }
                        Meets::AmongOthers => {
                            let mut blocks: FuturesUnordered<_> = std::iter::once(block).collect();
                            while blocks.next().await.is_some() {}
                        }
                        Meets::ThenACall => {
                            block.await.expect("its commit is answered");
                            call.await;
                        }
                        Meets::BesideACall => drop(tokio::join!(block, call)),
                    }
                    Ok(())
                };
                let ran = policy.run_idempotent(posting).await;
                assert!(matches!(ran, Err(ResilienceError::InDoubt)), "{ran:?}");
                false
            }))
        };
        started.notified().await;
        clock.advance_until(|| unit.is_finished()).await;
        let told = unit.await.expect("a unit that ends");
        assert_eq!(told, Err(UnhonouredError::IN_DOUBT), "{meets:?}");
        assert_eq!(made.load(Ordering::Relaxed), 1, "{meets:?}");
    }
}

/// What an attempt's block did before it was cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Did {
    /// It read, and commits.
    Read,
    /// The same, work waiting for that commit.
    ReadAndHeld,
    /// It wrote and failed, and rolls back.
    Failed,
    /// It wrote, and a handle on it outlives it.
    Escaped,
    /// It wrote and holds work, and answers over a statement the server refused.
    Refused,
    /// The same, over one it gave up on.
    Dropped,
}

/// An attempt whose block leaves nothing to make twice is sent again, wherever it is cut; work held
/// for a commit is made twice as a write is.
#[tokio::test]
async fn an_attempt_whose_block_left_nothing_is_sent_again() {
    let clock = StillClock::hold();
    let (_app, policy) = impatient().await;
    for did in [
        Did::Read,
        Did::ReadAndHeld,
        Did::Failed,
        Did::Escaped,
        Did::Refused,
        Did::Dropped,
    ] {
        let (attempts, answer) = match did {
            Did::ReadAndHeld => (1, Err(UnhonouredError::IN_DOUBT)),
            _ => (3, Ok(false)),
        };
        let peer = PostgresPeer::start().await;
        peer.script(|script| {
            script.replies = vec![("COMMIT", Reply::Silent), ("ROLLBACK", Reply::Silent)];
            if did == Did::Refused {
                let refused = Reply::Refused(Refusal::error("40001"));
                script.replies.push(("SELECT 1", refused));
            }
        });
        let made = Arc::new(AtomicU32::new(0));
        let unit = {
            let (policy, made) = (Arc::clone(&policy), Arc::clone(&made));
            tokio::spawn(unit(peer.pool(), TransactionPolicy::Pool, async move {
                let escaped = std::sync::Mutex::new(Vec::new());
                let making = || async {
                    made.fetch_add(1, Ordering::Relaxed);
                    let block = atomic(async {
                        match did {
                            Did::Read | Did::ReadAndHeld => {
                                asked().await.expect("a server that answers");
                            }
                            _ => write().await,
                        }
                        match did {
                            Did::Read => {}
                            Did::ReadAndHeld => after_commit(async {}).await,
                            Did::Failed => return Err(AtomicError::Escaped),
                            Did::Escaped => {
                                let handle = current_executor().expect("a block runs here");
                                escaped.lock().unwrap().push(handle);
                            }
                            Did::Refused => {
                                after_commit(async {}).await;
                                asked().await.expect_err("it is refused");
                            }
                            Did::Dropped => {
                                after_commit(async {}).await;
                                assert!(futures_util::poll!(pin!(write())).is_pending());
                            }
                        }
                        Ok(())
                    });
                    block.await.map_err(|met| LedgerFailed(met.into()))
                };
                let failed = policy.run_idempotent(making).await;
                let failed = failed.expect_err("nothing it did is kept");
                let in_doubt = matches!(failed, ResilienceError::InDoubt);
                assert_eq!(in_doubt, did == Did::ReadAndHeld, "{failed:?}");
                false
            }))
        };
        clock.until(|| sent(&peer, "BEGIN")).await;
        clock.advance_until(|| unit.is_finished()).await;
        let told = unit.await.expect("a unit that ends");
        assert_eq!(told, answer, "{did:?}");
        assert_eq!(made.load(Ordering::Relaxed), attempts, "{did:?}");
        let commits = matches!(did, Did::Read | Did::ReadAndHeld);
        assert_eq!(sent(&peer, "COMMIT"), commits, "{did:?}");
    }
}
