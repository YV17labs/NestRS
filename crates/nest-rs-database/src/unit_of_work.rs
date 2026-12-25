//! [`DatabaseUnitOfWork`] — the units of work every edge runs, over the framework's own pool.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::{BoxFuture, ready};
use nest_rs_core::Edge;
use tokio::time::{Instant, timeout_at};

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
/// Its statements run one at a time. Where one, or an atomic block, keeps the turn for longer than a
/// statement may take, its wait for a connection included, the next is refused, and undoes nothing.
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
                    deadline: spec.deadline,
                }))
            }
        }
    }

    /// What its caller gave up on ends first, then its transaction, each within what a statement
    /// may take; and a second past them.
    fn settle_net(&self) -> Duration {
        2 * self.pool.statement_wait() + Duration::from_secs(1)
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
            "the unit failed over a commit it saw no answer to; its writes may have landed",
        );
        Box::pin(ready(Settlement::Unhonoured(UnhonouredError::IN_DOUBT)))
    }
}

/// A unit in a transaction of its own.
struct InTransaction {
    installed: Arc<Installed>,
    deadline: Option<Instant>,
}

impl OpenUnit for InTransaction {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::clone(&self.installed) as Arc<dyn Executor>
    }

    fn settle(self: Box<Self>, ok: bool) -> BoxFuture<'static, Settlement> {
        let (transaction, escaped) = self.installed.taken();
        // Nothing to send and nothing to run: settled without a task.
        if transaction.is_untouched() && !escaped {
            return Box::pin(ready(Settlement::Settled));
        }
        let (deadline, transport) = (self.deadline, transaction.transport());
        let (ended, task) = transaction.settling(ok, escaped);
        Box::pin(async move {
            let ended = ended.await;
            if !ended.kept() {
                return settlement(ended, ok);
            }
            let Some(deadline) = deadline else {
                drop(task.await);
                return Settlement::Settled;
            };
            if timeout_at(deadline, task).await.is_err() {
                tracing::debug!(
                    target: ORM,
                    transport,
                    "after-commit work outlived the unit's deadline",
                );
            }
            Settlement::Settled
        })
    }
}

/// What a transaction that `ended` so means for its unit.
fn settlement(ended: Ended, ok: bool) -> Settlement {
    Settlement::Unhonoured(match ended {
        // The body runs the same way again.
        Ended::Escaped if ok => UnhonouredError::deterministic(ESCAPED),
        Ended::Poisoned { clears } => UnhonouredError::new(POISONED, clears),
        Ended::Refused(met) => UnhonouredError::new(COMMIT_FAILED, met.class().may_clear()),
        // Never run again: what it wrote may stand.
        Ended::InDoubt(_) => UnhonouredError::IN_DOUBT,
        Ended::Settled { .. } | Ended::Escaped => return Settlement::Settled,
    })
}
