use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::module;

use crate::config::ServerTimingConfig;
use crate::interceptor::ServerTimingInterceptor;

/// Add to `#[module(imports = [...])]` to attach the `Server-Timing` header to
/// every response but a `401`, `403`, `407` or `429` — in the development and
/// test profiles, and elsewhere once [`ServerTimingConfig::enabled`] says so.
///
/// ```
/// use nest_rs_config::Surface;
/// use nest_rs_core::module;
/// use nest_rs_server_timing::{ServerTimingConfig, ServerTimingModule};
///
/// #[module(imports = [ServerTimingModule])]
/// struct ApiModule;
///
/// #[module(imports = [ServerTimingModule::for_root(ServerTimingConfig { enabled: Surface::Open })])]
/// struct EverywhereModule;
/// ```
#[module(
    imports = [nest_rs_config::__private::feature::<ServerTimingConfig>()],
    providers = [ServerTimingInterceptor],
)]
pub struct ServerTimingModule;

impl ServerTimingModule {
    /// Pin `config` as the base the process's `<PREFIX>_SERVER_TIMING__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_SERVER_TIMING__*` over [`ServerTimingConfig`]'s defaults.
    pub fn for_root(config: ServerTimingConfig) -> ServerTimingSetup {
        ConfigModule::setup(config)
    }
}

/// [`DynamicModule`](nest_rs_core::DynamicModule) returned by
/// [`ServerTimingModule::for_root`].
pub type ServerTimingSetup = ConfigSetup<ServerTimingModule, ServerTimingConfig>;
