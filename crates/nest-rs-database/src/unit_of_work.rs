//! [`DatabaseUnitOfWork`] — the units of work every edge runs, over the framework's own pool.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{BoxFuture, ready};
use nest_rs_core::{
    Continuation, Edge, TaskContext, Unanswered, contained_panic, error_message, panic, within,
};
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

use crate::engine_error::{EngineError, ErrorClass};
use crate::error::UnhonouredError;
use crate::executor::Executor;
use crate::pool::DatabasePool;
use crate::target::ORM;
use crate::unit::{OpenUnit, Settlement, TransactionPolicy, UnitOfWork, UnitSpec};
use crate::unit_pool::UnitPool;
use crate::unit_transaction::{Around, Ended, Installed, UnitTransaction};

const ESCAPED: &str =
    "the unit's transaction handle outlived it, so nothing it wrote could be committed";
const POISONED: &str = "a statement inside the unit's transaction failed, was refused or was \
                        dropped, so nothing it wrote could be committed";
const COMMIT_FAILED: &str = "the unit's transaction could not be committed";

/// A unit of work on the pool, or in a transaction its first statement opens, committed where
/// it succeeds and rolled back otherwise.
///
/// A transaction settles on a task of its own, so an edge that stops waiting cuts no `COMMIT`,
/// and the pool closes once every one of them ended.
pub struct DatabaseUnitOfWork {
    pool: DatabasePool,
}

impl DatabaseUnitOfWork {
    /// The units of work over `pool`.
    pub fn new(pool: DatabasePool) -> Self {
        Self { pool }
    }
}

impl UnitOfWork for DatabaseUnitOfWork {
    fn open(&self, spec: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        let edge = spec.unit.edge();
        let transport = edge.map_or(spec.unit.name(), Edge::as_str);
        let pool = UnitPool::new(self.pool.clone());
        match spec.policy {
            TransactionPolicy::Pool => Ok(Box::new(OnPool {
                pool: Arc::new(pool),
                transport,
            })),
            TransactionPolicy::PerUnit => {
                let transaction = UnitTransaction::new(Around::Pool(pool), transport);
                Ok(Box::new(InTransaction {
                    installed: Arc::new(Installed::new(transaction)),
                    net: self.settle_net(),
                    deadline: spec.deadline,
                }))
            }
        }
    }

    /// A second past the wait its `COMMIT` ends by, or one nothing answers would be said twice.
    fn settle_net(&self) -> Duration {
        self.pool.statement_wait() + Duration::from_secs(1)
    }
}

/// A unit whose statements commit on their own.
struct OnPool {
    pool: Arc<UnitPool>,
    transport: &'static str,
}

impl OpenUnit for OnPool {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::clone(&self.pool) as Arc<dyn Executor>
    }

    fn settle(self: Box<Self>, ok: bool) -> BoxFuture<'static, Settlement> {
        if ok || !self.pool.commits_unseen() {
            return Box::pin(ready(Settlement::Settled));
        }
        tracing::error!(
            target: ORM,
            transport = self.transport,
            outcome = "in_doubt",
            "the unit was cut while an atomic block's commit ran; its writes may have landed",
        );
        Box::pin(ready(Settlement::Unhonoured(UnhonouredError::IN_DOUBT)))
    }
}

/// A unit in a transaction of its own.
struct InTransaction {
    installed: Arc<Installed>,
    /// How long the transaction's own end is waited for.
    net: Duration,
    deadline: Option<Instant>,
}

impl OpenUnit for InTransaction {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::clone(&self.installed) as Arc<dyn Executor>
    }

    fn settle(self: Box<Self>, ok: bool) -> BoxFuture<'static, Settlement> {
        let (net, deadline) = (self.net, self.deadline);
        let (transaction, escaped) = self.installed.taken();
        let transport = transaction.transport();
        // Nothing to send and nothing to run: settled without a task.
        if transaction.is_untouched() && !escaped {
            return Box::pin(ready(Settlement::Settled));
        }
        let pool = transaction.pool().pool().clone();
        let (answer, answered) = oneshot::channel();
        // What names the unit crosses with it: a line filed on a bare task would not.
        let settling = TaskContext::capture(Continuation::Commit).carry(async move {
            let settled = panic::contain(async move {
                let (ended, held) = transaction.settle(ok, escaped).await;
                // The edge may have stopped listening, and the settle goes on.
                let _unheard = answer.send(settlement(ended, ok, transport));
                held.run().await;
            });
            if let Err(payload) = settled.await {
                contained_panic!(
                    target: ORM,
                    payload.as_ref(),
                    "a unit's settle panicked",
                    transport,
                );
            }
        });
        let settled = pool.settles().spawn(settling);
        Box::pin(async move {
            let settlement = match within(net, answered).await {
                Ok(Ok(settlement)) => settlement,
                // It unwound before it answered, and said so.
                Ok(Err(_)) | Err(Unanswered::Panicked(_)) => return unanswered(ok),
                Err(_) => {
                    overdue(ok, transport, net);
                    return unanswered(ok);
                }
            };
            let Some(deadline) = deadline else {
                drop(settled.await);
                return settlement;
            };
            if timeout_at(deadline, settled).await.is_err() {
                tracing::debug!(
                    target: ORM,
                    transport,
                    "after-commit work outlived the unit's deadline",
                );
            }
            settlement
        })
    }
}

fn overdue(ok: bool, transport: &'static str, net: Duration) {
    let net_ms = u64::try_from(net.as_millis()).unwrap_or(u64::MAX);
    if ok {
        tracing::error!(
            target: ORM,
            transport,
            outcome = "in_doubt",
            net_ms,
            "the unit's commit did not answer within its net; its writes may have landed",
        );
    } else {
        tracing::warn!(
            target: ORM,
            transport,
            net_ms,
            "the unit's rollback did not answer within its net; it goes on",
        );
    }
}

/// What a settle that never answered means: a commit that may have landed, or a rollback, whose
/// failure stands.
fn unanswered(ok: bool) -> Settlement {
    match ok {
        true => Settlement::Unhonoured(UnhonouredError::IN_DOUBT),
        false => Settlement::Settled,
    }
}

/// What a transaction that `ended` so means for its unit.
fn settlement(ended: Ended, ok: bool, transport: &'static str) -> Settlement {
    Settlement::Unhonoured(match ended {
        // The body runs the same way again.
        Ended::Escaped if ok => UnhonouredError::deterministic(ESCAPED),
        Ended::Poisoned { clears } => UnhonouredError::new(POISONED, clears),
        Ended::Refused(met) => uncommitted(&met, transport),
        Ended::Unbegun | Ended::Kept | Ended::Undone | Ended::Escaped => {
            return Settlement::Settled;
        }
    })
}

/// Why a `COMMIT` answered with `met` keeps nothing, or may have kept everything: one that never
/// answered is not run again, since what it wrote may stand.
fn uncommitted(met: &EngineError, transport: &'static str) -> UnhonouredError {
    let error = error_message(met);
    match met.class() {
        ErrorClass::Conflict => {
            tracing::warn!(target: ORM, transport, %error, "serialization conflict at commit");
            UnhonouredError::retryable(COMMIT_FAILED)
        }
        ErrorClass::ConnectionLost | ErrorClass::Unanswered => {
            tracing::error!(
                target: ORM,
                transport,
                outcome = "in_doubt",
                %error,
                "the unit's commit was not answered; its writes may have landed",
            );
            UnhonouredError::IN_DOUBT
        }
        _ => {
            tracing::error!(
                target: ORM,
                transport,
                %error,
                retryable = false,
                "transaction commit failed",
            );
            UnhonouredError::deterministic(COMMIT_FAILED)
        }
    }
}
