//! [`OAuthClientModule`] — wires a configured [`OAuthClient`] as global infrastructure.

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::{Collecting, ContainerBuilder, Module, Registering, Unnamed};
use nest_rs_encryption::{Encrypter, EncryptionConfig};

use crate::client::OAuthClient;
use crate::config::OAuthClientConfig;

/// DI module that provides a single configured [`OAuthClient`], read bare from
/// `<PREFIX>_OAUTH__CLIENT__*`, which keeps each flow under the keys
/// `<PREFIX>_ENCRYPTION__*` set; for social login, use `nest-rs-social`.
pub struct OAuthClientModule;

impl OAuthClientModule {
    /// Pin `config` as the base the process's `<PREFIX>_OAUTH__CLIENT__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_OAUTH__CLIENT__*` over [`OAuthClientConfig`]'s defaults.
    pub fn for_root(config: OAuthClientConfig) -> OAuthClientSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`OAuthClientModule::for_root`] returns.
pub type OAuthClientSetup = ConfigSetup<OAuthClientModule, OAuthClientConfig>;

impl Module for OAuthClientModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        let builder = ConfigModule::provide_feature::<Unnamed, OAuthClientConfig>(builder);
        ConfigModule::provide_feature::<Unnamed, EncryptionConfig>(builder)
            .provide_factory_after::<OAuthClient, (OAuthClientConfig, EncryptionConfig), _, _>(
                |container| async move {
                    let config = ConfigModule::resolved::<OAuthClientConfig>(&container)?;
                    let encrypter = Encrypter::of(&container)?;
                    OAuthClient::from_variables((*config).clone(), encrypter)
                        .map_err(anyhow::Error::new)
                },
            )
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}
