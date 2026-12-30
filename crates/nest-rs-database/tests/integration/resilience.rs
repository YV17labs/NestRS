//! What a policy makes of a call whose commit is in doubt, over the framework's own ORM.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use nest_rs_core::{Problem, ToProblem, injectable, instance, module};
use nest_rs_database::{AtomicError, TransactionPolicy, UnhonouredError, atomic};
use nest_rs_resilience::{
    ResilienceConfig, ResilienceError, ResilienceModule, ResiliencePolicy, resilient,
};
use nest_rs_testing::HeadlessApp;

use crate::postgres_peer::{PostgresPeer, Refusal, Reply};
use crate::unit_of_work::{unit, write, write_alone};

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
