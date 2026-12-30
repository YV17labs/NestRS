//! [`GeoIpModule`] — provides [`GeoIp`] over the country file a deployment names.

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::{Collecting, ContainerBuilder, Module, Registering, Unnamed};

use crate::{GeoIp, GeoIpConfig};

nest_rs_core::inventory::submit! {
    nest_rs_core::DependencyRemedy::new(
        std::any::TypeId::of::<GeoIp>,
        "Import `nest_rs::geoip::GeoIpModule`, which reads the deployment's country file.",
    )
}

/// Provides `Arc<GeoIp>` over the file `<PREFIX>_GEOIP__DATABASE` names, read at boot. No
/// file, or one that cannot be used, never stops the boot.
pub struct GeoIpModule;

impl GeoIpModule {
    /// Pin `config` as the base the process's `<PREFIX>_GEOIP__*` variables overlay, per
    /// field, never a `.env` file's ([`Config`](nest_rs_config::Config)).
    pub fn for_root(config: GeoIpConfig) -> GeoIpSetup {
        ConfigModule::setup(config)
    }
}

/// The configured import [`GeoIpModule::for_root`] returns.
pub type GeoIpSetup = ConfigSetup<GeoIpModule, GeoIpConfig>;

impl Module for GeoIpModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, GeoIpConfig>(builder)
            .provide_factory_after::<GeoIp, (GeoIpConfig,), _, _>(|container| async move {
                let config = ConfigModule::resolved::<GeoIpConfig>(&container)?;
                Ok(GeoIp::open(&config).await)
            })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}
