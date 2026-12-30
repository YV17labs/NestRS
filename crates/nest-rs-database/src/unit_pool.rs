//! [`UnitPool`] — the pool as a unit of work holds it.

use std::sync::Arc;

use crate::atomic::AtomicBlock;
use crate::engine_error::EngineError;
use crate::executor::{Executor, HeldPool, Holds};
use crate::held_work::wait_for_held_work;
use crate::lease::Lease;
use crate::outbox::OutboxKept;
use crate::pool::DatabasePool;
use crate::unit_transaction::{Around, Ended, Installed, UnitTransaction};
use crate::unseen_commits::UnseenCommits;

/// What the lines of an atomic block's own transaction name in place of an edge.
const ATOMIC: &str = "atomic";

/// The pool, each statement committing on its own there and an atomic block in a transaction of
/// its own.
#[derive(Clone)]
pub(crate) struct UnitPool {
    pool: DatabasePool,
    unseen: Arc<UnseenCommits>,
}

impl UnitPool {
    pub(crate) fn new(pool: DatabasePool) -> Self {
        Self {
            pool,
            unseen: Arc::default(),
        }
    }

    /// The same pool, for work that has a unit of its own.
    pub(crate) fn anew(&self) -> Self {
        Self::new(self.pool.clone())
    }

    pub(crate) fn pool(&self) -> &DatabasePool {
        &self.pool
    }

    pub(crate) async fn lease(&self) -> Result<Lease, EngineError> {
        self.pool.lease().await
    }

    /// What no caller has seen answered of it.
    pub(crate) fn unseen(&self) -> &UnseenCommits {
        &self.unseen
    }

    /// Settle a block's own `transaction`, then wait for what it held to have run.
    pub(crate) async fn settle(
        &self,
        transaction: &Arc<UnitTransaction>,
        ok: bool,
        escaped: bool,
    ) -> Ended {
        if transaction.is_untouched() && !escaped {
            return Ended::Settled { kept: ok };
        }
        // Where no statement opened one, there is no `COMMIT` to doubt.
        let commits = ok && !escaped && transaction.is_begun();
        if commits {
            self.unseen.sent();
        }
        let unseen = Arc::clone(&self.unseen);
        let transaction = Arc::clone(transaction);
        let (ended, task) = transaction.settling(ok, escaped, move |ended| match ended {
            Ended::InDoubt(_) => unseen.said(),
            _ if commits => unseen.answered(),
            _ => {}
        });
        let ended = ended.await;
        if ended.kept() {
            wait_for_held_work(task, None, ATOMIC).await;
        }
        ended
    }
}

impl Executor for UnitPool {
    fn holds(&self) -> Holds<'_> {
        Holds::Pool(self)
    }
}

impl HeldPool for UnitPool {
    fn transaction(&self) -> Arc<dyn AtomicBlock> {
        let own = UnitTransaction::new(Around::Pool(self.clone()), ATOMIC);
        Arc::new(Installed::new(own))
    }

    /// None, as its transactions hold none.
    fn outbox(&self) -> Option<&dyn OutboxKept> {
        None
    }
}
