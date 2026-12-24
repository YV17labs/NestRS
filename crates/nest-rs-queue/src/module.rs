//! [`QueueModule`] — the activation seam of the consumer side: imported, it
//! attaches the [`QueueWorker`] that runs every reachable
//! `#[process]` method over the queue backend a binding bound.

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::__private::RuntimeModule;
use nest_rs_core::{Collecting, ContainerBuilder, Module, Registering, Unnamed};
use nest_rs_encryption::EncryptionConfig;

use crate::{QueueConfig, QueueWorker};

/// Attaches the [`QueueWorker`] to a worker app. A listed `#[process]` host
/// brings it, so the app importing a queue adapter runs its jobs, and a
/// producer-only app, which imports no adapter, attaches no worker; a backend
/// binding at the app's root (Redis's `RedisQueueModule`) supplies the consumer
/// the worker runs.
pub struct QueueModule;

/// What a `#[process]` method runs on, which `#[processor]` brings.
pub const RUNTIME: &[RuntimeModule] = &[RuntimeModule::of::<QueueModule>()];

impl QueueModule {
    /// Pin `config` as the base the process's `<PREFIX>_QUEUE__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_QUEUE__*` over [`QueueConfig`]'s defaults.
    pub fn for_root(config: QueueConfig) -> QueueSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`QueueModule::for_root`] returns.
pub type QueueSetup = ConfigSetup<QueueModule, QueueConfig>;

impl Module for QueueModule {
    // A bare import still reads `<PREFIX>_QUEUE__*`; a `for_root(cfg)`'s
    // declared value supersedes this env-only one. The keys are read and none
    // is asked for: an app whose queues are clear sets none.
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        let builder = ConfigModule::provide_feature::<Unnamed, QueueConfig>(builder);
        ConfigModule::provide_feature::<Unnamed, EncryptionConfig>(builder)
    }

    // Registered once however many modules import it, so two importers attach
    // one worker, never two pools of permits running each method twice over.
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.provide_transport(|_| Ok(QueueWorker::new()))
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::{App, Container, Discovery, LateFactoryError, TransportContribution};

    use super::*;

    /// A hand-written importer that imports the module in its register alone.
    struct RegistersOnly;

    impl Module for RegistersOnly {
        fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
            builder.import::<QueueModule>()
        }
    }

    #[tokio::test]
    async fn the_module_imported_in_a_register_alone_fails_the_boot_naming_its_config() {
        let Err(refused) = App::builder().module::<RegistersOnly>().build().await else {
            panic!("the worker would run on a config nothing resolved");
        };
        let late = refused
            .downcast_ref::<LateFactoryError>()
            .unwrap_or_else(|| panic!("not the late-factory refusal: {refused:#}"));
        assert_eq!(late.type_name, std::any::type_name::<QueueConfig>());
    }

    #[test]
    fn two_imports_attach_one_worker() {
        let container = Container::builder()
            .provide(QueueConfig::default())
            .provide(EncryptionConfig::default())
            .import::<QueueModule>()
            .import::<QueueModule>()
            .build()
            .expect("the container builds");
        let contributions = Discovery::new(&container).meta::<TransportContribution>();
        assert_eq!(contributions.len(), 1);
        assert_eq!(contributions[0].meta.name(), "queue");
    }
}
