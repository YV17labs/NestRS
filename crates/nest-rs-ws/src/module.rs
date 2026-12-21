//! [`WsModule`] — provides each gateway's [`WsServer`] registry, and resolves
//! [`WsConfig`].
//!
//! [`WsServer`]: crate::WsServer

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::__private::RuntimeModule;
use nest_rs_core::module;
use nest_rs_http::HttpModule;

use crate::config::WsConfig;
use crate::registries::WsRegistries;

/// DI module that provides each gateway's [`WsServer`] registry and resolves
/// [`WsConfig`]. A listed gateway brings it; import it where a service pushes
/// to clients.
///
/// It attaches no transport: a gateway brings the HTTP transport it upgrades
/// from itself, and a port pushing to clients opens no listener in a binary
/// serving no gateway.
///
/// [`WsServer`]: crate::WsServer
#[module(imports = [nest_rs_config::__private::feature::<WsConfig>()], providers = [WsRegistries])]
pub struct WsModule;

impl WsModule {
    /// Pin `config` as the base the process's `<PREFIX>_WS__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_WS__*` over [`WsConfig`]'s defaults.
    pub fn for_root(config: WsConfig) -> WsSetup {
        ConfigModule::setup(config)
    }
}

/// [`DynamicModule`](nest_rs_core::DynamicModule) returned by
/// [`WsModule::for_root`]: resolves [`WsConfig`] (the process's variables
/// over the pinned base), then brings the base [`WsModule`] wiring.
pub type WsSetup = ConfigSetup<WsModule, WsConfig>;

/// What a gateway runs on, which `#[messages]` brings: the transport it
/// upgrades from, and the registry it reads.
pub const RUNTIME: &[RuntimeModule] = &[
    RuntimeModule::of::<HttpModule>(),
    RuntimeModule::of::<WsModule>(),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::WsServer;
    use nest_rs_core::Container;
    use std::sync::Arc;

    struct Probe;

    nest_rs_core::inventory::submit! {
        crate::registries::WsRegistryEntry {
            key: || std::any::TypeId::of::<WsServer<Probe>>(),
            label: "WsServer<Probe>",
            provide: |builder| builder.provide(WsServer::<Probe>::default()),
        }
    }

    #[test]
    fn provides_the_server_registry() {
        let container = Container::builder()
            .provide(WsConfig::default())
            .import::<WsModule>()
            .build()
            .expect("the container builds");
        let server: Option<Arc<WsServer<Probe>>> = container.get();
        assert!(server.is_some());
    }

    fn pinned_ws() -> WsSetup {
        WsModule::for_root(WsConfig {
            max_connection: Some(std::time::Duration::from_secs(42)),
            ..WsConfig::default()
        })
    }

    #[module(imports = [pinned_ws()])]
    struct PinnedWsHost;

    #[tokio::test]
    async fn for_root_pins_the_config_and_still_provides_the_server() {
        use nest_rs_core::App;
        use std::time::Duration;

        // The pinned value materializes in the factory phase, so the app is booted.
        let app = App::builder()
            .module::<PinnedWsHost>()
            .build()
            .await
            .expect("the pinned-config module boots");

        let cfg: Option<Arc<WsConfig>> = app.container().get();
        assert_eq!(
            cfg.expect("pinned WsConfig resolves").max_connection,
            Some(Duration::from_secs(42)),
        );
        let server: Option<Arc<WsServer<Probe>>> = app.container().get();
        assert!(server.is_some(), "for_root still provides the registry");
    }
}
