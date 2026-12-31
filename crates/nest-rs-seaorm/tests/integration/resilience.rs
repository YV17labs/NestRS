//! What a policy makes of a call whose atomic block, a transaction of its own on
//! the pool, ended on a commit in doubt.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use nest_rs_core::{Problem, ToProblem, injectable, instance, module};
use nest_rs_database::{TransactionPolicy, UnhonouredError, after_commit, atomic};
use nest_rs_resilience::{
    ResilienceConfig, ResilienceError, ResilienceModule, ResiliencePolicy, resilient,
};
use nest_rs_seaorm::ServiceError;
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::HeadlessApp;

use crate::Reply;
use crate::unit::{committing, job_on, write};

#[instance]
struct Ledger;

/// Every failure of the ledger's under one status, a retry's.
#[derive(Debug, thiserror::Error)]
#[error("the ledger failed")]
struct LedgerFailed(#[from] ServiceError);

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
    async fn post_once(&self) -> Result<(), LedgerFailed> {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        Ok(atomic(write()).await?)
    }

    #[resilient(ledger, idempotent)]
    async fn post(&self) -> Result<(), ResilienceError<LedgerFailed>> {
        self.post_once().await
    }

    #[resilient(ledger, idempotent, retry_if = |_| true)]
    async fn post_whatever_failed(&self) -> Result<(), ResilienceError<LedgerFailed>> {
        self.post_once().await
    }

    /// The block's failure under a detail of the service's own, as a service says one.
    async fn post_opaquely(&self) -> Result<(), ResilienceError<ServiceError>> {
        let posting = || async {
            self.attempts.fetch_add(1, Ordering::Relaxed);
            atomic(write())
                .await
                .map_err(|e: ServiceError| ServiceError::internal_because("could not post", e))
        };
        self.ledger.run_idempotent(posting).await
    }

    async fn post_by_hand(&self) -> Result<(), ResilienceError<LedgerFailed>> {
        self.ledger.run_idempotent(|| self.post_once()).await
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
async fn a_call_whose_blocks_commit_is_in_doubt_is_never_sent_again() {
    let app = HeadlessApp::builder()
        .module::<LedgerModule>()
        .build_headless()
        .await
        .expect("the policy boots");
    let service = app
        .container()
        .get::<LedgerService>()
        .expect("it is listed");
    for in_doubt in [true, false] {
        for way in ["the keys left out", "retry_if", "by hand", "opaquely"] {
            service.attempts.store(0, Ordering::Relaxed);
            let reply = move || match in_doubt {
                true => Reply::Lost,
                false => Reply::Refused(vec![(b'S', "ERROR"), (b'C', "40001"), (b'M', "refused")]),
            };
            let posting = Arc::clone(&service);
            let told = job_on(TransactionPolicy::Pool, committing(reply), async move {
                let answered = match way {
                    "retry_if" => posting.post_whatever_failed().await,
                    "by hand" => posting.post_by_hand().await,
                    "opaquely" => posting.post_opaquely().await.map_err(|met| match met {
                        ResilienceError::Failed(why) => ResilienceError::Failed(LedgerFailed(why)),
                        ResilienceError::InDoubt => ResilienceError::InDoubt,
                        refused => panic!("{way}: {refused}"),
                    }),
                    _ => posting.post().await,
                };
                match answered.expect_err("no commit of it is confirmed") {
                    ResilienceError::Failed(LedgerFailed(why)) if !in_doubt => Err(why),
                    ResilienceError::InDoubt if in_doubt => Err(ServiceError::internal("in doubt")),
                    refused => panic!("{way}: {refused}"),
                }
            })
            .await;
            let doubt = in_doubt.then_some(UnhonouredError::IN_DOUBT);
            assert_eq!(told, Err(doubt), "{way}");
            let attempts = if in_doubt { 1 } else { 3 };
            assert_eq!(
                service.attempts.load(Ordering::Relaxed),
                attempts,
                "{way}, in doubt: {in_doubt}"
            );
        }
    }
}

/// Where its policy's timeout finds an attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CutAt {
    /// Its `COMMIT` not sent.
    Writing,
    /// Its `ROLLBACK` sent, its block answering over a statement the server refused.
    RollingBack,
    /// Its `COMMIT` sent, and not answered.
    Committing,
    /// Its `COMMIT` answered, what it held running.
    Listening,
    /// The same, its body gone on to a call that does not answer.
    Calling,
    /// The same, that call beside its block.
    CallingBeside,
}

/// Cut before its `COMMIT` an attempt wrote nothing, and is sent again; cut as it waits for the
/// answer it is in doubt; and once answered it has its answer, whatever the work it held still does,
/// but where it waits for more than its block: it is in doubt then too.
#[tokio::test]
async fn an_attempt_its_timeout_cuts_is_sent_again_only_where_no_commit_was() {
    #[module(imports = [ResilienceModule])]
    struct Bare;

    let clock = StillClock::hold();
    let app = HeadlessApp::builder()
        .module::<Bare>()
        .provide(ResilienceConfig {
            // Sooner than a settle gives up on its answer.
            timeout: Duration::from_millis(400),
            breaker_window: None,
            ..ResilienceConfig::default()
        })
        .build_headless()
        .await
        .expect("the policy boots");
    let policy = app.container().get::<ResiliencePolicy>();
    let policy = policy.expect("its module built it");
    for (cut_at, attempts, told) in [
        (CutAt::Writing, 3, Err(None)),
        (CutAt::RollingBack, 3, Err(None)),
        (CutAt::Committing, 1, Err(Some(UnhonouredError::IN_DOUBT))),
        (CutAt::Listening, 1, Ok(())),
        (CutAt::Calling, 1, Err(Some(UnhonouredError::IN_DOUBT))),
        (
            CutAt::CallingBeside,
            1,
            Err(Some(UnhonouredError::IN_DOUBT)),
        ),
    ] {
        let made = Arc::new(AtomicU32::new(0));
        let reached = Arc::new(AtomicBool::new(false));
        let meets = {
            let reached = Arc::clone(&reached);
            move |statement: &str| match (cut_at, statement) {
                (CutAt::RollingBack, "INSERT INTO notes DEFAULT VALUES") => {
                    Reply::Refused(vec![(b'S', "ERROR"), (b'C', "40001"), (b'M', "refused")])
                }
                (CutAt::Committing, "COMMIT")
                | (CutAt::RollingBack, "ROLLBACK")
                | (CutAt::Writing, "INSERT INTO notes DEFAULT VALUES") => {
                    reached.store(true, Ordering::Relaxed);
                    Reply::Held(Arc::default(), Arc::default())
                }
                _ => Reply::Done,
            }
        };
        let (policy, making) = (Arc::clone(&policy), Arc::clone(&made));
        let listening = Arc::clone(&reached);
        let job = job_on(TransactionPolicy::Pool, meets, async move {
            let post = || async {
                making.fetch_add(1, Ordering::Relaxed);
                let block = atomic(async {
                    let written = write().await;
                    if cut_at != CutAt::RollingBack {
                        written?;
                    }
                    let running = Arc::clone(&listening);
                    after_commit(async move {
                        running.store(true, Ordering::Relaxed);
                        std::future::pending::<()>().await;
                    })
                    .await;
                    Ok::<_, ServiceError>(())
                });
                let call = std::future::pending::<()>();
                match cut_at {
                    CutAt::Calling => {
                        block.await?;
                        call.await;
                        Ok(())
                    }
                    CutAt::CallingBeside => tokio::join!(block, call).0,
                    _ => block.await,
                }
            };
            let failed = match policy.run_idempotent(post).await {
                Ok(()) => return Ok(()),
                Err(failed) => failed,
            };
            assert_eq!(
                matches!(failed, ResilienceError::InDoubt),
                !matches!(cut_at, CutAt::Writing | CutAt::RollingBack),
                "{failed:?}"
            );
            Err(ServiceError::internal("the post failed"))
        });
        let ran = clock.elapse_once(|| reached.load(Ordering::Relaxed), job);
        assert_eq!(ran.await, told, "{cut_at:?}");
        assert_eq!(made.load(Ordering::Relaxed), attempts, "{cut_at:?}");
    }
}
