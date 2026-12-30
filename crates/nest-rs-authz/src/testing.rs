//! What this crate's unit tests share.

use std::sync::Arc;

use nest_rs_database::{AtomicBlock, Executor, HeldPool, Holds, OutboxKept};

/// The pool of a unit reaching no database.
pub(crate) struct Handle;

impl Executor for Handle {
    fn holds(&self) -> Holds<'_> {
        Holds::Pool(self)
    }
}

impl HeldPool for Handle {
    fn transaction(&self) -> Arc<dyn AtomicBlock> {
        unreachable!("no test opens a block on this handle")
    }

    fn outbox(&self) -> Option<&dyn OutboxKept> {
        None
    }
}
