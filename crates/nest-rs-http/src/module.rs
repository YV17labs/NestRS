//! Activation seam for HTTP: importing [`HttpModule`] attaches the
//! [`HttpTransport`] at boot, configured through [`HttpModule::for_root`].

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::__private::RuntimeModule;
use nest_rs_core::{Collecting, ContainerBuilder, Module, Registering, Unnamed};

use crate::config::HttpConfig;
use crate::transport::HttpTransport;

/// The HTTP activation seam: it attaches the [`HttpTransport`] at boot. A
/// listed controller brings it, as does every module mounting on HTTP, each
/// importing it bare, and the app still runs one server; the app imports
/// [`HttpModule::for_root`] only to pin its config.
pub struct HttpModule;

/// What a controller runs on, which `#[routes]` brings.
pub const RUNTIME: &[RuntimeModule] = &[RuntimeModule::of::<HttpModule>()];

impl HttpModule {
    /// Pin `config` as the base the process's `<PREFIX>_HTTP__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_HTTP__*` over [`HttpConfig`]'s defaults.
    pub fn for_root(config: HttpConfig) -> HttpSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`HttpModule::for_root`] returns.
pub type HttpSetup = ConfigSetup<HttpModule, HttpConfig>;

impl Module for HttpModule {
    // A bare import still reads `<PREFIX>_HTTP__*`; a `for_root(cfg)`'s
    // declared value supersedes this env-only one.
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, HttpConfig>(builder)
    }

    // Registered once however many modules import it, so a feature importing
    // it beside the app's `for_root` binds no second server to the port.
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder.provide_transport(|c| {
            let cfg = ConfigModule::resolved::<HttpConfig>(c)?;
            HttpTransport::from_config(&cfg)
        })
    }
}
