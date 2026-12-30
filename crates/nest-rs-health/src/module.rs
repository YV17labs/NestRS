//! [`HealthModule`] — mounts the probe routes, resolves [`HealthConfig`],
//! fills the indicator registry at the kernel's wiring step, and hands the
//! service's container back at its close step.

use std::any::TypeId;

use nest_rs_config::{ConfigModule, ConfigSetup};
use nest_rs_core::__private::{ModuleDescriptor, ProbeRuntime};
use nest_rs_core::{Container, ContainerBuilder, Module, ReachableProviders, Registering, module};
use nest_rs_http::__private::ProbeHost;
use nest_rs_http::HttpModule;

use crate::config::HealthConfig;
use crate::controller::HealthController;
use crate::indicator::HealthIndicator;
use crate::service::HealthService;

#[module(
    imports = [nest_rs_config::__private::feature::<HealthConfig>(), HttpModule, HealthWiring],
    providers = [
        HealthService,
        HealthController,
    ],
)]
/// Provides the health probe endpoints, over the [`HttpModule`] it imports
/// bare. Import it to mount `/health` and let
/// any reachable provider contribute `#[liveness]`/`#[readiness]`/`#[startup]`
/// indicators, and any imported module attach an
/// [`IndicatorEntry`](nest_rs_core::IndicatorEntry).
pub struct HealthModule;

impl HealthModule {
    /// Pin `config` as the base the process's `<PREFIX>_HEALTH__*` variables
    /// overlay, per field, never a `.env` file's
    /// ([`Config`](nest_rs_config::Config)); the bare import reads
    /// `<PREFIX>_HEALTH__*` over [`HealthConfig`]'s defaults.
    pub fn for_root(config: HealthConfig) -> HealthSetup {
        ConfigModule::setup(config)
    }
}

/// [`DynamicModule`](nest_rs_core::DynamicModule) returned by
/// [`HealthModule::for_root`].
pub type HealthSetup = ConfigSetup<HealthModule, HealthConfig>;

nest_rs_core::inventory::submit! {
    ProbeRuntime {
        import: "nest_rs::health::HealthModule",
        attached: serves_probes,
        hosts: indicator_hosts,
    }
}

/// Whether the app mounts the probes: `HealthModule` registers their service.
fn serves_probes(container: &Container) -> bool {
    container.get::<HealthService>().is_some()
}

/// Every `#[indicators]` host this binary links, named as the module listing
/// it names it.
fn indicator_hosts() -> Vec<(&'static str, TypeId)> {
    nest_rs_core::inventory::iter::<HealthIndicator>()
        .filter_map(|indicator| {
            let host = indicator.host_type_id();
            let listed = nest_rs_core::inventory::iter::<ModuleDescriptor>()
                .flat_map(|module| module.providers)
                .find(|provider| (provider.provider)() == host)?;
            Some((listed.name, host))
        })
        .collect()
}

/// Attaches the indicator wiring, the close that undoes it, and the mark that
/// makes the controller's routes probes: `#[module]` takes only imports and
/// providers, so this hand-written module carries the steps for
/// [`HealthModule`].
struct HealthWiring;

impl Module for HealthWiring {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
            .attach_meta::<HealthController, _>(ProbeHost)
            .provide_wiring("nest_rs::health::indicators", wire_indicators)
            .provide_close::<HealthService, _, _>(|svc| async move {
                svc.release_container();
                Ok(())
            })
    }
}

/// Hand the service the assembled container and the indicators it runs — the
/// decorated methods and the entries modules attached — once they are known
/// to answer under distinct names.
fn wire_indicators(container: &Container) -> anyhow::Result<()> {
    if let Some(svc) = container.get::<HealthService>() {
        let reachable = ReachableProviders::of(container, crate::service::INDICATORS)?;
        let indicators = crate::service::wired(container, &reachable);
        // The report's fold by name would silently keep one of two verdicts.
        crate::service::check_names(&indicators)?;
        svc.install(container, &reachable, indicators);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indicators_wired_over_a_container_no_app_sealed_are_refused_naming_their_reader() {
        let by_hand = Container::builder()
            .provide(HealthService::default())
            .build()
            .expect("the container builds");

        let Err(refused) = wire_indicators(&by_hand) else {
            panic!("an ungated discovery is refused, never served whole");
        };

        let ungated = refused
            .downcast_ref::<nest_rs_core::UngatedDiscoveryError>()
            .unwrap_or_else(|| panic!("not the ungated refusal: {refused:#}"));
        assert_eq!(ungated.reader, "indicator");
    }
}
