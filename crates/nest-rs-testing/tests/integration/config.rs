//! Namespaced config end-to-end: a config a provider injects loads with no
//! import, a seed winning over the factory and held, as an override is, to the
//! checks a read passes, and a config pinned in code overridden per field.

use nest_rs_config::var_name;
use std::any::TypeId;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nest_rs_config::{Config, ConfigError, ConfigModule, ConfigService, MapSource, config};
use nest_rs_core::{
    Collecting, Container, ContainerBuilder, ContainerError, DynamicModule, GlobalInterceptors,
    Interceptor, Layer, Next, Outcome, UnitContext, Unnamed, async_trait, injectable, module,
};
use nest_rs_http::HttpConfig;
use nest_rs_testing::{HeadlessApp, TestAppBuilder};

#[config(namespace = "demoapp")]
#[derive(Clone, Debug)]
struct DemoConfig {
    url: String,
    #[validate(range(min = 1))]
    max_connections: u32,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            max_connections: 10,
        }
    }
}

#[injectable]
struct DemoService {
    #[inject]
    cfg: Arc<DemoConfig>,
}

impl DemoService {
    fn url(&self) -> &str {
        &self.cfg.url
    }
    fn max_connections(&self) -> u32 {
        self.cfg.max_connections
    }
}

#[module(providers = [DemoService])]
struct DemoModule;

#[test]
fn from_env_maps_each_namespaced_var_from_its_source() {
    let service = ConfigService::with_source(
        "demoapp",
        Arc::new(MapSource::from_iter([
            (var_name("demoapp", "URL"), "postgres://from-env/app"),
            (var_name("demoapp", "MAX_CONNECTIONS"), "7"),
        ])),
    );
    let cfg = DemoConfig::from_env(&service, Default::default()).expect("reads from the source");
    assert_eq!(cfg.url, "postgres://from-env/app");
    assert_eq!(cfg.max_connections, 7);
}

/// The provider's `#[inject] Arc<DemoConfig>` is the whole declaration: the
/// boot queues the config's factory, and a seed still wins over it.
#[tokio::test]
async fn an_injected_config_loads_with_no_import_and_a_seed_overrides_the_factory() {
    let app = HeadlessApp::builder()
        .module::<DemoModule>()
        .build_headless()
        .await
        .expect("the config-backed module boots");
    let svc = app
        .container()
        .get::<DemoService>()
        .expect("DemoService is registered");
    assert_eq!(svc.url(), "", "unset ⇒ the config's in-code default");
    assert_eq!(svc.max_connections(), 10);
    assert!(
        app.container().get::<DemoConfig>().is_some(),
        "the loaded config is a factory output, present in the container"
    );

    let app = HeadlessApp::builder()
        .module::<DemoModule>()
        .provide(DemoConfig {
            url: "postgres://seeded/app".into(),
            max_connections: 99,
        })
        .build_headless()
        .await
        .expect("the seeded config boots");
    let svc = app.container().get::<DemoService>().unwrap();
    assert_eq!(
        svc.url(),
        "postgres://seeded/app",
        "the seed wins over the factory"
    );
    assert_eq!(svc.max_connections(), 99);
}

/// A config only an unimported module's provider injects: linked, never read.
#[config(namespace = "unreached_probe")]
#[derive(Clone, Debug, Default)]
struct UnreachedConfig {
    token: Option<String>,
}

#[injectable]
struct Unreached {
    #[inject]
    _cfg: Arc<UnreachedConfig>,
}

#[module(providers = [Unreached])]
struct UnreachedModule;

/// The load is gated by the provider that asks for it: a config whose only
/// reader sits in a module the app does not import is never read.
#[tokio::test]
async fn a_config_no_reached_provider_injects_is_never_loaded() {
    let _ = UnreachedModule;
    let app = HeadlessApp::builder()
        .module::<DemoModule>()
        .build_headless()
        .await
        .expect("the app boots");
    assert!(app.container().get::<UnreachedConfig>().is_none());
}

/// A config with a key the deployment must set, unset here.
#[config(namespace = "doubled_probe")]
#[derive(Clone, Debug, Default)]
struct DoubledConfig {
    #[validate(length(min = 1))]
    token: String,
}

trait Signs: Send + Sync {}

trait Verifies: Send + Sync {}

#[injectable]
struct Signer {
    #[inject]
    _cfg: Arc<DoubledConfig>,
}

impl Signs for Signer {}

impl Verifies for Signer {}

#[module(providers = [Signer as dyn Signs, Signer as dyn Verifies])]
struct SignerModule;

struct SignsNothing;

impl Signs for SignsNothing {}

/// A provider the test doubles is never built, so what it alone injects need not
/// exist, whichever of its keys the double takes.
#[tokio::test]
async fn a_config_only_an_overridden_provider_injects_is_never_loaded() {
    let by_trait = HeadlessApp::builder()
        .module::<SignerModule>()
        .override_dyn::<dyn Signs>(Arc::new(SignsNothing));
    let by_type = HeadlessApp::builder()
        .module::<SignerModule>()
        .override_value(Signer {
            _cfg: Arc::default(),
        });
    for doubled in [by_trait, by_type] {
        let app = doubled
            .build_headless()
            .await
            .expect("the config is asked for by nothing");
        assert!(app.container().get::<DoubledConfig>().is_none());
    }
}

#[injectable]
struct Auditor {
    #[inject]
    _cfg: Arc<DoubledConfig>,
}

#[module(imports = [SignerModule], providers = [Auditor])]
struct AuditedSignerModule;

#[tokio::test]
async fn a_config_a_provider_still_built_injects_is_loaded_and_checked() {
    let undoubled = HeadlessApp::builder().module::<SignerModule>();
    let doubled_beside_another = HeadlessApp::builder()
        .module::<AuditedSignerModule>()
        .override_dyn::<dyn Signs>(Arc::new(SignsNothing));
    for reading in [undoubled, doubled_beside_another] {
        let Err(refused) = reading.build_headless().await else {
            panic!("a provider would hold a config nobody checked");
        };
        let refused = format!("{refused:#}");
        let variable = var_name("doubled_probe", "TOKEN");
        assert!(refused.contains(&variable), "{refused}");
    }
}

/// An app-wide layer holding a config.
#[injectable]
#[derive(Layer)]
struct SignedInterceptor {
    #[inject]
    _cfg: Arc<DoubledConfig>,
}

#[async_trait]
impl Interceptor for SignedInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

/// Another, holding the same.
#[injectable]
#[derive(Layer)]
struct SealedInterceptor {
    #[inject]
    _cfg: Arc<DoubledConfig>,
}

#[async_trait]
impl Interceptor for SealedInterceptor {
    async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
        next.run(cx).await
    }
}

#[module(providers = [GlobalInterceptors<(SignedInterceptor,)>])]
struct PooledModule;

#[module(providers = [SignedInterceptor, GlobalInterceptors<(SignedInterceptor,)>])]
struct ListedAndPooledModule;

#[module(providers = [GlobalInterceptors<(SignedInterceptor, SealedInterceptor)>])]
struct PooledBesideAnotherModule;

/// A pool answers for each layer it lists that no double stands in for.
#[tokio::test]
async fn a_config_only_a_doubled_app_wide_layer_injects_is_never_loaded() {
    let doubling = |app: TestAppBuilder| {
        app.override_value(SignedInterceptor {
            _cfg: Arc::default(),
        })
    };
    for app in [
        HeadlessApp::builder().module::<PooledModule>(),
        HeadlessApp::builder().module::<ListedAndPooledModule>(),
    ] {
        let app = doubling(app)
            .build_headless()
            .await
            .unwrap_or_else(|refused| panic!("the config is asked for by nothing: {refused:#}"));
        assert!(app.container().get::<DoubledConfig>().is_none());
    }
    for reading in [
        HeadlessApp::builder().module::<PooledModule>(),
        doubling(HeadlessApp::builder().module::<PooledBesideAnotherModule>()),
    ] {
        let Err(refused) = reading.build_headless().await else {
            panic!("a layer would hold a config nobody checked");
        };
        let refused = format!("{refused:#}");
        let variable = var_name("doubled_probe", "TOKEN");
        assert!(refused.contains(&variable), "{refused}");
    }
}

/// What every configurable module's `for_root(cfg)` does: hand the pinned struct
/// to `ConfigModule::provide_root`.
struct DemoPinnedSetup(DemoConfig);

impl DynamicModule for DemoPinnedSetup {
    fn module() -> TypeId {
        TypeId::of::<Self>()
    }

    fn collect(&self, builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_root(self.0.clone(), builder)
    }
}

fn pinned_module() -> DemoPinnedSetup {
    DemoPinnedSetup(DemoConfig {
        max_connections: 42,
        ..Default::default()
    })
}

#[module(imports = [pinned_module()], providers = [DemoService])]
struct DemoPinnedModule;

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_pinned_config_still_lets_the_environment_override_each_field() {
    // `Jail` returns nothing, and `#[tokio::test]` would already be running a
    // runtime, so the boot runs inside and reports through `seen`.
    let mut seen: Option<(String, u32)> = None;
    figment::Jail::expect_with(|jail| {
        jail.set_env(var_name("demoapp", "URL"), "postgres://from-deployment/app");
        seen = Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(async {
                    let app = HeadlessApp::builder()
                        .module::<DemoPinnedModule>()
                        .build_headless()
                        .await
                        .expect("the pinned-config module boots");
                    let svc = app.container().get::<DemoService>().unwrap();
                    (svc.url().to_owned(), svc.max_connections())
                }),
        );
        Ok(())
    });

    let (url, max_connections) = seen.expect("the jailed boot ran");
    assert_eq!(
        url, "postgres://from-deployment/app",
        "a deployment variable must reach a module configured in code",
    );
    assert_eq!(
        max_connections, 42,
        "and the field the call site actually pinned must survive",
    );
}

#[tokio::test]
async fn a_pinned_field_survives_an_environment_that_says_nothing() {
    let app = HeadlessApp::builder()
        .module::<DemoPinnedModule>()
        .build_headless()
        .await
        .expect("the pinned-config module boots");
    let svc = app.container().get::<DemoService>().unwrap();
    assert_eq!(svc.max_connections(), 42, "the pin is the base");
    assert_eq!(svc.url(), "", "and an unpinned field keeps its own default");
}

#[tokio::test]
async fn a_seed_outside_the_validation_its_read_passes_fails_the_boot_naming_the_namespace() {
    let Err(refused) = HeadlessApp::builder()
        .module::<DemoModule>()
        .provide(DemoConfig {
            url: String::new(),
            max_connections: 0,
        })
        .build_headless()
        .await
    else {
        panic!("a seed no read would accept boots");
    };
    let config = refused
        .downcast_ref::<ConfigError>()
        .unwrap_or_else(|| panic!("not the config's refusal: {refused:#}"));
    assert!(
        matches!(config, ConfigError::Validation { namespace, .. } if namespace == "demoapp"),
        "{refused:#}"
    );
}

/// A driver's own suite builds by hand, so a seed passes there the checks it
/// passes in an app's boot.
#[test]
fn a_seed_outside_the_validation_its_read_passes_is_refused_by_a_container_built_by_hand() {
    let Err(ContainerError::SeedRefused(refused)) = Container::builder()
        .provide(DemoConfig {
            url: String::new(),
            max_connections: 0,
        })
        .import::<DemoModule>()
        .build()
    else {
        panic!("a seed no read would accept builds by hand");
    };
    let config = refused
        .downcast_ref::<ConfigError>()
        .unwrap_or_else(|| panic!("not the config's refusal: {refused:#}"));
    assert!(
        matches!(config, ConfigError::Validation { namespace, .. } if namespace == "demoapp"),
        "{refused:#}"
    );
}

static PROBE_BUILT: AtomicBool = AtomicBool::new(false);

struct Probe;

/// A factory reading the seeded `HttpConfig`, as a pool reads its own.
struct ProbeSetup;

impl DynamicModule for ProbeSetup {
    fn module() -> TypeId {
        TypeId::of::<Self>()
    }

    fn collect(&self, builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, HttpConfig>(builder)
            .provide_factory_after::<Probe, (HttpConfig,), _, _>(|_| async {
                PROBE_BUILT.store(true, Ordering::SeqCst);
                Ok(Probe)
            })
    }
}

fn probe() -> ProbeSetup {
    ProbeSetup
}

#[module(imports = [probe()])]
struct ProbeModule;

#[tokio::test]
async fn a_seed_or_an_override_past_a_bound_fails_the_boot_before_any_factory_reads_it() {
    let hands: [fn(TestAppBuilder, HttpConfig) -> TestAppBuilder; 3] = [
        |app, config| app.provide(config),
        |app, config| app.override_value(config),
        |app, config| app.override_arc(Arc::new(config)),
    ];
    for hand in hands {
        let past_its_bound = HttpConfig {
            shutdown_timeout: Duration::MAX,
            ..HttpConfig::default()
        };
        let Err(refused) = hand(
            HeadlessApp::builder().module::<ProbeModule>(),
            past_its_bound,
        )
        .build_headless()
        .await
        else {
            panic!("a config past its bound boots");
        };
        assert!(
            refused.to_string().contains("HttpConfig::shutdown_timeout"),
            "{refused:#}"
        );
        assert!(
            !PROBE_BUILT.load(Ordering::SeqCst),
            "the factory reading the config never ran"
        );
    }
}

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_valid_seed_is_kept_as_seeded_whatever_the_environment_says() {
    let mut seen: Option<String> = None;
    figment::Jail::expect_with(|jail| {
        jail.set_env(var_name("demoapp", "URL"), "postgres://from-deployment/app");
        seen = Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(async {
                    let app = HeadlessApp::builder()
                        .module::<DemoModule>()
                        .provide(DemoConfig {
                            url: "postgres://seeded/app".into(),
                            max_connections: 3,
                        })
                        .build_headless()
                        .await
                        .expect("a valid seed boots");
                    app.container()
                        .get::<DemoService>()
                        .unwrap()
                        .url()
                        .to_owned()
                }),
        );
        Ok(())
    });
    assert_eq!(seen.as_deref(), Some("postgres://seeded/app"));
}
