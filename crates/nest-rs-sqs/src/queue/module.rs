//! [`SqsQueueModule`] — the queue port's binding over the instance's
//! [`SqsClient`]: the port's `Jobs` and its `BoundConsumer`.

use std::borrow::Borrow;
use std::marker::PhantomData;
use std::time::Duration;

use nest_rs_config::{ConfigModule, ConfigSetup, ForInstance, Namespaced, instance_namespace};
use nest_rs_core::{Collecting, ContainerBuilder, Instance, Module, Registering, Unnamed};
use nest_rs_queue::{BACKEND_REMEDY, BACKEND_TIMEOUT, BoundConsumer, Jobs};

use super::consumer::SqsQueueConsumer;
use super::{SqsQueueConfig, SqsQueueProducer};
use crate::{SqsClient, SqsConfig, SqsError, SqsModule};

/// The queue port bound to SQS, on the instance `I`: it provides the port's
/// `Jobs` over [`SqsQueueProducer`], and the consumer the port's worker runs
/// every `#[process]` method through. It imports [`SqsModule`] for its
/// instance, so the composition root names it alone.
///
/// The bare import reads `<PREFIX>_SQS__QUEUE__*` (the lease, and whether a
/// worker creates the queues it consumes);
/// [`SqsQueueModule::for_root`] pins it in code.
///
/// ```no_run
/// use nest_rs_core::module;
/// use nest_rs_queue::QueueModule;
/// use nest_rs_sqs::SqsQueueModule;
///
/// #[module(imports = [SqsQueueModule, QueueModule])]
/// pub struct WorkerModule;
/// ```
pub struct SqsQueueModule<I = Unnamed>(PhantomData<fn() -> I>);

impl SqsQueueModule {
    /// Pin the binding's config, the base its variables overlay: the default
    /// instance takes an [`SqsQueueConfig`], a named one `(Marker, config)`.
    pub fn for_root<I: Instance>(
        config: impl Into<ForInstance<I, SqsQueueConfig>>,
    ) -> SqsQueueSetup<I> {
        ConfigModule::setup(config)
    }
}

/// The configured import [`SqsQueueModule::for_root`] returns.
pub type SqsQueueSetup<I = Unnamed> = ConfigSetup<SqsQueueModule<I>, SqsQueueConfig, I>;

impl<I: Instance> SqsQueueModule<I> {
    fn bind(builder: ContainerBuilder) -> ContainerBuilder {
        SqsClient::<I>::netted(builder, "the queue port", BACKEND_TIMEOUT)
            .provide_factory_after::<SqsQueueProducer<I>, (SqsClient<I>,), _, _>(
                |container| async move {
                    Ok(SqsQueueProducer::new(SqsClient::<I>::of(
                        &container,
                        "SqsQueueModule",
                    )?))
                },
            )
            .provide_declared_factory_after::<Jobs, (SqsQueueProducer<I>,), _, _>(
                BACKEND_REMEDY,
                |container| async move {
                    let producer = container.get::<SqsQueueProducer<I>>().ok_or_else(|| {
                        anyhow::anyhow!("SqsQueueModule: SqsQueueProducer was not resolved")
                    })?;
                    Ok(Jobs::new(producer))
                },
            )
            .provide_declared_factory_after::<
                BoundConsumer,
                (SqsClient<I>, I::Of<SqsQueueConfig>),
                _,
                _,
            >(BACKEND_REMEDY, |container| async move {
                let client = SqsClient::<I>::of(&container, "SqsQueueModule")?;
                let held = ConfigModule::resolved_for::<I, SqsQueueConfig>(&container)?;
                let config: &SqsQueueConfig = (*held).borrow();
                renewable::<I>(config.lease, client.budget())?;
                Ok(BoundConsumer::new(SqsQueueConsumer::new(
                    client,
                    config.lease,
                    config.create_queues,
                )))
            })
    }
}

impl<I: Instance> Module for SqsQueueModule<I> {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        Self::bind(ConfigModule::provide_feature::<I, SqsQueueConfig>(builder))
            .import::<SqsModule<I>>()
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.import::<SqsModule<I>>()
    }
}

/// Refuse a lease whose renewal, sent a third into it, could land after it
/// lapsed though it waits out the whole call budget.
fn renewable<I: Instance>(lease: Duration, budget: Duration) -> Result<(), SqsError> {
    if nest_rs_queue::lease_fits_renewal(lease, budget) {
        return Ok(());
    }
    Err(SqsError::BudgetPastLease {
        budget,
        lease,
        lease_var: SqsQueueConfig::LEASE.var(&instance_namespace::<I>(SqsQueueConfig::NAMESPACE)),
        budget_var: SqsConfig::OPERATION_TIMEOUT
            .var(&instance_namespace::<I>(SqsConfig::NAMESPACE)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_fit_and_a_lease_no_renewal_fits_is_refused() {
        let budget = SqsConfig::default().operation_timeout;
        assert!(renewable::<Unnamed>(SqsQueueConfig::default().lease, budget).is_ok());
        let Err(refused) = renewable::<Unnamed>(Duration::from_secs(10), budget) else {
            panic!("a lease no renewal fits must be refused");
        };
        let rendered = refused.to_string();
        assert!(
            rendered.contains(&nest_rs_config::var_name("sqs__queue", "LEASE_SECS"))
                && rendered.contains(&nest_rs_config::var_name("sqs", "OPERATION_TIMEOUT_SECS")),
            "{rendered}"
        );
    }
}
