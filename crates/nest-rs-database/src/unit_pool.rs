//! [`UnitPool`] — the pool as a unit of work holds it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::atomic::AtomicBlock;
use crate::engine_error::EngineError;
use crate::executor::{Executor, HeldPool, Holds};
use crate::lease::Lease;
use crate::outbox::OutboxKept;
use crate::pool::DatabasePool;
use crate::unit_transaction::{Around, Ended, Installed, UnitTransaction};

/// What the lines of an atomic block's own transaction name in place of an edge.
const ATOMIC: &str = "atomic";

/// The pool, each statement committing on its own there and an atomic block in a transaction of
/// its own.
#[derive(Clone)]
pub(crate) struct UnitPool {
    pool: DatabasePool,
    /// How many commits no caller has seen answered.
    unseen: Arc<AtomicUsize>,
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

    /// Whether no caller saw a commit answered, a block's or a write's: what it wrote may have
    /// landed.
    pub(crate) fn commits_unseen(&self) -> bool {
        self.unseen.load(Ordering::Relaxed) > 0
    }

    /// A write ended whose commit nothing answered, or whose caller did not wait for that.
    pub(crate) fn unsaw(&self) {
        self.unseen.fetch_add(1, Ordering::Relaxed);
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
        let commits = usize::from(ok && !escaped);
        self.unseen.fetch_add(commits, Ordering::Relaxed);
        let (ended, task) = Arc::clone(transaction).settling(ok, escaped);
        let ended = ended.await;
        // Left up by a caller cut before here and by a commit nothing answered: its unit is in doubt.
        if !matches!(ended, Ended::InDoubt(_)) {
            self.unseen.fetch_sub(commits, Ordering::Relaxed);
        }
        if ended.kept() {
            drop(task.await);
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
