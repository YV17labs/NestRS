//! [`QueueOutboxModule`] — attaches the [`OutboxRelay`], which files what units
//! wrote into the outbox a data driver keeps.

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::{Collecting, ContainerBuilder, Module, Registering, Unnamed};

use super::{OutboxRelay, QueueOutboxConfig};

/// Attaches the [`OutboxRelay`]. A data driver's binding imports it bare beside
/// the `Arc<dyn OutboxStore>` it binds — SeaORM's
/// `SeaOrmDatabaseModule` does, under the umbrella's `queue` feature — so an app
/// binding a database and a queue backend lists nothing; the relay idles where
/// either is missing. An app pins its settings with
/// [`for_root`](QueueOutboxModule::for_root).
pub struct QueueOutboxModule;

impl QueueOutboxModule {
    /// Pin `config` as the base the process's `<PREFIX>_QUEUE__OUTBOX__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_QUEUE__OUTBOX__*` over [`QueueOutboxConfig`]'s defaults.
    pub fn for_root(config: QueueOutboxConfig) -> QueueOutboxSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`QueueOutboxModule::for_root`] returns.
pub type QueueOutboxSetup = ConfigSetup<QueueOutboxModule, QueueOutboxConfig>;

impl Module for QueueOutboxModule {
    // A bare import still reads `<PREFIX>_QUEUE__OUTBOX__*`; a
    // `for_root(cfg)`'s declared value supersedes this env-only one.
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, QueueOutboxConfig>(builder)
    }

    // Registered once however many bindings import it: one relay per app.
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.provide_transport(|_| Ok(OutboxRelay::new()))
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::{Container, Discovery, TransportContribution};

    use super::*;

    #[test]
    fn two_imports_attach_one_relay() {
        let container = Container::builder()
            .provide(QueueOutboxConfig::default())
            .import::<QueueOutboxModule>()
            .import::<QueueOutboxModule>()
            .build()
            .expect("the container builds");
        let contributions = Discovery::new(&container).meta::<TransportContribution>();
        assert_eq!(contributions.len(), 1);
        assert_eq!(contributions[0].meta.name(), "outbox");
    }
}
