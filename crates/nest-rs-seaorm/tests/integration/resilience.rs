//! What a policy makes of a call whose atomic block, a transaction of its own on
//! the pool, ended on a commit in doubt.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use nest_rs_core::{Problem, ToProblem, injectable, instance, module};
use nest_rs_database::{TransactionPolicy, UnhonouredError, atomic};
use nest_rs_resilience::{
    ResilienceConfig, ResilienceError, ResilienceModule, ResiliencePolicy, resilient,
};
use nest_rs_seaorm::ServiceError;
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
                    "opaquely" => match posting.post_opaquely().await {
                        Err(ResilienceError::Failed(why)) => return Err(why),
                        answered => panic!("no commit of it is confirmed: {answered:?}"),
                    },
                    _ => posting.post().await,
                };
                match answered.expect_err("no commit of it is confirmed") {
                    ResilienceError::Failed(LedgerFailed(why)) => Err(why),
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
