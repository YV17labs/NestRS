//! The pool's indicator, on the readiness and startup probes: whether the database answers it.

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
        .provide_meta(IndicatorEntry::new::<M>(
            NAME,
            ProbeKind::Readiness,
            answers,
        ))
        .provide_meta(IndicatorEntry::new::<M>(NAME, ProbeKind::Startup, answers))
}

fn answers(container: &Container) -> IndicatorFuture<'_> {
    Box::pin(async {
        let pool = container.get::<DatabasePool>().ok_or_else(|| {
            anyhow::anyhow!("the pool the `database` indicator asks is not in the container")
        })?;
        Ok(pool.check().await?)
    })
}
