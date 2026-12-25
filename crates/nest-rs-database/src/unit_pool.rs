//! [`UnitPool`] — the pool as a unit of work holds it.

use std::panic::resume_unwind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use nest_rs_core::{Continuation, TaskContext};

use crate::atomic::AtomicBlock;
use crate::engine_error::EngineError;
use crate::error::AtomicError;
use crate::executor::{Executor, HeldPool, Holds};
use crate::lease::Lease;
use crate::outbox::OutboxKept;
use crate::pool::DatabasePool;
use crate::unit_transaction::{Around, Ended, Installed, UnitTransaction};

/// What the lines of an atomic block's own transaction name in place of an edge.
const ATOMIC: &str = "atomic";

/// The pool, each statement committing on its own there and an atomic block in a transaction of
/// its own.
pub(crate) struct UnitPool {
    pool: DatabasePool,
    /// How many commits of its blocks no caller has seen answered: counted from the first block.
    unseen: OnceLock<Arc<AtomicUsize>>,
}

impl UnitPool {
    pub(crate) fn new(pool: DatabasePool) -> Self {
        Self {
            pool,
            unseen: OnceLock::new(),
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

    /// Whether a block's commit runs that its caller gave up on: what it wrote may have landed.
    pub(crate) fn commits_unseen(&self) -> bool {
        let unseen = self.unseen.get();
        unseen.is_some_and(|unseen| unseen.load(Ordering::Relaxed) > 0)
    }

    /// Settle a block's own `transaction`, on a task no caller cuts, then run what it held.
    pub(crate) async fn settle(
        &self,
        transaction: &Arc<UnitTransaction>,
        ok: bool,
        escaped: bool,
    ) -> Result<Ended, AtomicError> {
        if transaction.is_untouched() && !escaped {
            return Ok(Ended::Unbegun);
        }
        let unseen = Arc::clone(self.unseen.get_or_init(Arc::default));
        let commits = usize::from(ok);
        unseen.fetch_add(commits, Ordering::Relaxed);
        let transaction = Arc::clone(transaction);
        let settling = async move { transaction.settle(ok, escaped).await };
        let settling = TaskContext::capture(Continuation::Commit).carry(settling);
        let settled = self.pool.settles().spawn(settling).await;
        // A caller cut before here leaves the count up, so its unit answers in doubt.
        unseen.fetch_sub(commits, Ordering::Relaxed);
        match settled {
            Ok((ended, held)) => {
                held.run().await;
                Ok(ended)
            }
            Err(join) if join.is_panic() => resume_unwind(join.into_panic()),
            Err(join) => Err(AtomicError::Database(Box::new(join))),
        }
    }
}

impl Executor for UnitPool {
    fn holds(&self) -> Holds<'_> {
        Holds::Pool(self)
    }
}

impl HeldPool for UnitPool {
    fn transaction(&self) -> Arc<dyn AtomicBlock> {
        let unseen = Arc::clone(self.unseen.get_or_init(Arc::default));
        let pool = Self {
            pool: self.pool.clone(),
            unseen: OnceLock::from(unseen),
        };
        let own = UnitTransaction::new(Around::Pool(pool), ATOMIC);
        Arc::new(Installed::new(own))
    }

    /// None, as its transactions hold none.
    fn outbox(&self) -> Option<&dyn OutboxKept> {
        None
    }
}
