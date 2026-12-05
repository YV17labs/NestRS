//! [`SqsModule`] — the client seam. It opens the [`SqsClient`] this crate's
//! binding shares, and under the `health` feature attaches its indicator; the
//! binding imports it, by the instance it runs on.

use std::borrow::Borrow;
use std::marker::PhantomData;

use nest_rs_config::{ConfigModule, ConfigSetup, ForInstance};
use nest_rs_core::{Collecting, ContainerBuilder, Instance, Module, Registering, Unnamed};

use crate::{SqsClient, SqsConfig};

/// The SQS client of the instance `I`. The queue binding imports its
/// instance's, so an app names it only to pin its config, through
/// [`SqsModule::for_root`], or for a client reached by injection alone.
///
/// The default instance reads `<PREFIX>_SQS__*`; a `#[instance] struct
/// Billing` reads `<PREFIX>_SQS__BILLING__*` and is injected as
/// `Arc<SqsClient<Billing>>`.
///
/// ```no_run
/// use nest_rs_core::module;
/// use nest_rs_sqs::{SqsConfig, SqsModule};
///
/// #[module(imports = [SqsModule::for_root(SqsConfig {
///     region: Some("eu-west-1".into()),
///     ..SqsConfig::default()
/// })])]
/// pub struct AppModule;
/// ```
pub struct SqsModule<I = Unnamed>(PhantomData<fn() -> I>);

impl SqsModule {
    /// Pin the config of one instance, the base its variables overlay, per
    /// field: the default instance takes an [`SqsConfig`], a named one
    /// `(Marker, config)`.
    pub fn for_root<I: Instance>(config: impl Into<ForInstance<I, SqsConfig>>) -> SqsSetup<I> {
        ConfigModule::setup(config)
    }
}

/// The configured import [`SqsModule::for_root`] returns for the instance `I`.
pub type SqsSetup<I = Unnamed> = ConfigSetup<SqsModule<I>, SqsConfig, I>;

impl<I: Instance> Module for SqsModule<I> {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<I, SqsConfig>(builder)
            .provide_meta(SqsClient::<I>::declared_budget())
            .provide_factory_after::<SqsClient<I>, (I::Of<SqsConfig>,), _, _>(
                |container| async move {
                    let held = ConfigModule::resolved_for::<I, SqsConfig>(&container)?;
                    let config: &SqsConfig = (*held).borrow();
                    Ok(SqsClient::<I>::open(config).await?)
                },
            )
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        #[cfg(feature = "health")]
        let builder = crate::health::register::<I, Self>(builder);
        builder
    }
}
