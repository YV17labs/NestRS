//! [`EncryptionModule`] — provides the [`Encrypter`] over a deployment's keys.

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::{Collecting, ContainerBuilder, Module, Registering, Unnamed};

use crate::{Encrypter, EncryptionConfig};

nest_rs_core::inventory::submit! {
    nest_rs_core::DependencyRemedy::new(
        std::any::TypeId::of::<Encrypter>,
        "Import `nest_rs::encryption::EncryptionModule`, which reads the deployment's keys.",
    )
}

/// Provides `Arc<Encrypter>` over the keys `<PREFIX>_ENCRYPTION__*` set, and
/// fails the boot where none encrypts. What encrypts only where it is asked to,
/// a queue declared `encrypted`, needs no import of it.
pub struct EncryptionModule;

impl EncryptionModule {
    /// Pin `config` as the base the process's `<PREFIX>_ENCRYPTION__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)): the way in for a key a vault holds.
    pub fn for_root(config: EncryptionConfig) -> EncryptionSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`EncryptionModule::for_root`] returns.
pub type EncryptionSetup = ConfigSetup<EncryptionModule, EncryptionConfig>;

impl Module for EncryptionModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, EncryptionConfig>(builder)
            .provide_factory_after::<Encrypter, (EncryptionConfig,), _, _>(|container| async move {
                let encrypter = Encrypter::of(&container)?;
                encrypter.require_key()?;
                Ok(encrypter)
            })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}
