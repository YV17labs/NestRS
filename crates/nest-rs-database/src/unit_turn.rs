//! [`UnitTurn`] — the running unit's turn, which each of its statements takes.

use std::mem;
use std::sync::Arc;

use tokio::sync::OwnedMutexGuard;

use crate::engine_error::{EngineError, ErrorClass};
use crate::executor::current_executor;
use crate::lease::Lease;
use crate::target::ORM;
use crate::unit_pool::UnitPool;
use crate::unit_transaction::{Installed, Stands, UnitTransaction};
use crate::unseen_commit::UnseenCommit;

const NO_UNIT: &str = "a statement runs on the executor of the unit of work its edge runs it in \
                       (a request, a message, an operation, an attempt, a tick, a listener's \
                       call, a hook), and none runs here: a task spawned off a unit opens its own, \
                       and a binary of the app runs its services in App::system_unit";
const NO_TRANSACTION: &str = "a lock needs a transaction, and this unit runs without one: put the \
                              read and its write in `atomic`";
const FOREIGN: &str = "the unit of work running here is another driver's, whose own API alone runs \
                       on it";

/// The running unit's turn: its statements, and the atomic blocks in it, run one at a time.
pub struct UnitTurn {
    on: On,
    /// Whether a write runs in it that nothing vouches for yet.
    writing: bool,
}

enum On {
    Pool {
        pool: UnitPool,
        lease: Option<Box<Lease>>,
    },
    Transaction {
        transaction: Arc<UnitTransaction>,
        stands: OwnedMutexGuard<Stands>,
    },
}

impl UnitTurn {
    /// The turn a read takes.
    pub async fn to_read() -> Result<Self, EngineError> {
        Self::taken(false).await
    }

    /// The turn a write takes. Dropped before [`keep`](Self::keep) vouches for it, refused or cut,
    /// it leaves its unit able only to roll back: a caller goes on past a refusal through
    /// [`atomic`](fn@crate::atomic).
    pub async fn to_write() -> Result<Self, EngineError> {
        Self::taken(true).await
    }

    /// The turn a lock takes, whose unit runs in a transaction: one of the pool's would let it go as
    /// its statement ends.
    pub async fn to_lock() -> Result<Self, EngineError> {
        let turn = Self::to_read().await?;
        match turn.on {
            On::Transaction { .. } => Ok(turn),
            On::Pool { .. } => Err(EngineError::met(ErrorClass::Refused, NO_TRANSACTION)),
        }
    }

    /// That no unit of work runs here.
    pub fn in_no_unit() -> EngineError {
        no_unit(NO_UNIT)
    }

    async fn taken(writing: bool) -> Result<Self, EngineError> {
        let executor = current_executor().ok_or_else(Self::in_no_unit)?;
        let held = executor.holds();
        let on = if let Some(pool) = held.downcast_ref::<UnitPool>() {
            On::Pool {
                pool: pool.clone(),
                lease: None,
            }
        } else if let Some(installed) = held.downcast_ref::<Installed>() {
            let transaction = Arc::clone(installed.transaction());
            let stands = transaction.turn().await?;
            On::Transaction {
                transaction,
                stands,
            }
        } else {
            return Err(no_unit(FOREIGN));
        };
        Ok(Self { on, writing })
    }

    /// The connection its statement runs on: one of the pool's, or the one its transaction is
    /// open on, opened by the first statement that asks.
    pub async fn lease(&mut self) -> Result<&mut Lease, EngineError> {
        let Self { on, writing } = self;
        match on {
            On::Pool { pool, lease } => match lease {
                Some(lease) => Ok(lease),
                None => Ok(lease.insert(Box::new(pool.lease().await?))),
            },
            On::Transaction {
                transaction,
                stands,
            } => {
                // Cut, or refused its turn, as it waits: nothing of it was sent, so it condemns
                // nothing, and may be asked again.
                let writes = mem::take(writing);
                let mut begun = transaction.begun(stands).await;
                if let Ok(lease) = &mut begun {
                    lease.catch_up().await;
                }
                let unsent = |met: &EngineError| met.class() == ErrorClass::NoTurn;
                *writing = writes && !begun.as_ref().is_err_and(unsent);
                begun
            }
        }
    }

    /// What the transaction running here met of another, where nothing it sent since was answered: none
    /// on a pool, or where nothing was sent.
    pub async fn conflict() -> Option<EngineError> {
        let mut turn = Self::to_read().await.ok()?;
        match &mut turn.on {
            On::Transaction { stands, .. } => stands.conflict(),
            On::Pool { .. } => None,
        }
    }

    /// How many rows its transaction inserted, changed or erased, and keeps where it commits: none
    /// where nothing was sent, or on a pool.
    pub fn written(&mut self) -> u64 {
        match &mut self.on {
            On::Transaction { stands, .. } => stands.written(),
            On::Pool { .. } => 0,
        }
    }

    /// Vouch for what the write did, or for its having done nothing.
    pub fn keep(mut self) {
        self.writing = false;
    }
}

impl Drop for UnitTurn {
    fn drop(&mut self) {
        match &mut self.on {
            On::Transaction { stands, .. } if self.writing => stands.condemn(false),
            On::Transaction { .. } => {}
            // Whoever took the turn: a read may write too, by a function its SQL calls.
            On::Pool { lease, .. } => match lease.as_ref().and_then(|lease| lease.doubt()) {
                Some(true) => UnseenCommit::sent().lost(),
                Some(false) => drop(UnseenCommit::sent()),
                None => {}
            },
        }
    }
}

fn no_unit(hint: &'static str) -> EngineError {
    tracing::error!(target: ORM, hint, "no ambient database executor");
    EngineError::met(
        ErrorClass::NoUnit,
        format!("no ambient database executor: {hint}"),
    )
}
