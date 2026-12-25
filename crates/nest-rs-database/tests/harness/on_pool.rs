//! [`OnPool`] — a write of `Repo`, run in a unit of work of its own.

use std::sync::Arc;

use nest_rs_core::operation_log::{Kind, Unit};
use nest_rs_database::__private::{DatabasePool, DatabaseUnitOfWork};
use nest_rs_database::{ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec, run_unit};

const TICK: Unit = nest_rs_core::__private::declare_unit(
    "nest-rs-schedule",
    "nest_rs::schedule",
    Kind::Internal,
    "schedule.tick",
);

/// A write of `Repo`, run in a unit of work of its own that works for no one and keeps each
/// statement as it runs.
pub(crate) trait OnPool: IntoFuture {
    /// What it answers.
    async fn run(self, pool: &DatabasePool) -> Self::Output;
}

impl<W: IntoFuture<IntoFuture: Send, Output: Send>> OnPool for W {
    async fn run(self, pool: &DatabasePool) -> W::Output {
        let binding: Arc<dyn UnitOfWork> = Arc::new(DatabaseUnitOfWork::new(pool.clone()));
        let spec = UnitSpec::new(TICK, ExecutorScope::Job, TransactionPolicy::Pool);
        let unkept = |why| panic!("a pool settles nothing: {why}");
        run_unit(Some(&binding), spec, self.into_future(), |_| true, unkept).await
    }
}
