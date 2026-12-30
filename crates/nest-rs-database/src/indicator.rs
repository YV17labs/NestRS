//! The pool's indicator, on the readiness and startup probes: whether it lends a connection.

use nest_rs_core::{
    Container, ContainerBuilder, IndicatorEntry, IndicatorFuture, Module, ProbeKind,
};

use crate::pool::DatabasePool;

/// The probe body's key: the crate owning the pool.
const NAME: &str = "database";

/// `builder` with the pool's indicator, attached by `M`, the module opening the pool. Liveness
/// never waits on it: a database outage is no reason to restart the process.
pub(crate) fn register<M: Module>(builder: ContainerBuilder) -> ContainerBuilder {
    builder
        .provide_meta(IndicatorEntry::new::<M>(NAME, ProbeKind::Readiness, lent))
        .provide_meta(IndicatorEntry::new::<M>(NAME, ProbeKind::Startup, lent))
}

/// Take a connection and give it back: the pool lends none but one that answered within the
/// second or answers now, so the check sends nothing of its own.
fn lent(container: &Container) -> IndicatorFuture<'_> {
    Box::pin(async {
        let pool = container.get::<DatabasePool>().ok_or_else(|| {
            anyhow::anyhow!("the pool the `database` indicator asks is not in the container")
        })?;
        pool.lease().await?;
        Ok(())
    })
}
