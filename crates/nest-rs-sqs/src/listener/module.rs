//! [`SqsListenerModule<L>`] — attaches one listener's transport — and
//! [`SqsListenersModule`], the settings and the client every listener of an
//! instance shares.

use std::marker::PhantomData;

use nest_rs_config::{ConfigModule, ConfigSetup, ForInstance};
use nest_rs_core::{Collecting, ContainerBuilder, Instance, Module, Registering, Unnamed};

use super::worker::SqsListenerWorker;
use super::{SqsListener, SqsListenerConfig};
use crate::SqsModule;

/// Attaches the listener `L` to the app, over the SQS client of the instance
/// `I`: a transport long-polling `L::QUEUE` and handing each message to `L`,
/// which a module of the app lists in its `providers`. It imports
/// [`SqsListenersModule`] for its instance, so the module importing it names
/// nothing else.
///
/// ```no_run
/// use nest_rs_core::{injectable, module};
/// use nest_rs_sqs::{ForeignMessage, SqsListener, SqsListenerModule};
///
/// #[injectable]
/// #[derive(Default)]
/// pub struct UploadsListener;
///
/// impl SqsListener for UploadsListener {
///     const QUEUE: &'static str = "uploads";
///
///     async fn handle(&self, message: ForeignMessage) -> anyhow::Result<()> {
///         Ok(())
///     }
/// }
///
/// #[module(providers = [UploadsListener], imports = [SqsListenerModule<UploadsListener>])]
/// pub struct UploadsSqsModule;
/// ```
pub struct SqsListenerModule<L, I = Unnamed>(PhantomData<fn() -> (L, I)>);

impl<L: SqsListener, I: Instance> Module for SqsListenerModule<L, I> {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder.import::<SqsListenersModule<I>>()
    }

    // One transport per listener type, however many modules import it.
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
            .import::<SqsListenersModule<I>>()
            .provide_transport(|_| Ok(SqsListenerWorker::<L, I>::new()))
    }
}

/// What every [`SqsListenerModule`] of the instance `I` shares: its
/// [`SqsListenerConfig`] (`<PREFIX>_SQS__LISTENER__*`) and the
/// [`SqsModule`] client. An app names it only to pin that config, through
/// [`SqsListenersModule::for_root`].
pub struct SqsListenersModule<I = Unnamed>(PhantomData<fn() -> I>);

impl SqsListenersModule {
    /// Pin the listeners' config, the base their variables overlay: the
    /// default instance takes an [`SqsListenerConfig`], a named one
    /// `(Marker, config)`.
    pub fn for_root<I: Instance>(
        config: impl Into<ForInstance<I, SqsListenerConfig>>,
    ) -> SqsListenersSetup<I> {
        ConfigModule::setup(config)
    }
}

/// The configured import [`SqsListenersModule::for_root`] returns.
pub type SqsListenersSetup<I = Unnamed> = ConfigSetup<SqsListenersModule<I>, SqsListenerConfig, I>;

impl<I: Instance> Module for SqsListenersModule<I> {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<I, SqsListenerConfig>(builder).import::<SqsModule<I>>()
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.import::<SqsModule<I>>()
    }
}
