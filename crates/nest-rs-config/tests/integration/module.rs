//! An app reading any config registers the active environment, with no
//! import of its own, and says once when the process declared none; a test's
//! override or seed of the environment stands in for it; the default
//! instance's config resolves through its `Config::resolve`; a generic config
//! loads where a module queues it; a config that fails to read fails the boot
//! with its own refusal, however it is loaded; one no decorated host holds is
//! plain data; and a config hosts a hook with no statement of its own.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs_config::{
    Config, ConfigError, ConfigModule, ConfigService, Environment, Result, config, var_name,
};
use nest_rs_core::__private::FieldProbe;
use nest_rs_core::{
    App, AppBuilder, Collecting, ContainerBuilder, FactoryFailedError, MissingDependencyError,
    Module, Registering, Unnamed, hooks, injectable, module,
};
use nest_rs_testing::LogCapture;
use validator::Validate;

const UNDECLARED: &str = "no environment declared; running as production";

/// Boot `KilnsRead` with `<PREFIX>_ENV` holding `declared` (`""` declares
/// none), returning the environment it registered and what the boot filed.
fn boot_declaring(declared: &str) -> (Environment, LogCapture) {
    boot_handed(declared, |app| app)
}

/// [`boot_declaring`] of the app `hand` hands values to before it boots.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn boot_handed(declared: &str, hand: fn(AppBuilder) -> AppBuilder) -> (Environment, LogCapture) {
    let mut booted = None;
    figment::Jail::expect_with(|jail| {
        jail.set_env(Environment::var_name(), declared);
        let logs = LogCapture::install();
        let app = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("test runtime")
            .block_on(async { hand(App::builder().module::<KilnsRead>()).build().await })
            .expect("the readers boot");
        let environment = *app
            .container()
            .get::<Environment>()
            .expect("the first config read registers the active environment");
        booted = Some((environment, logs));
        Ok(())
    });
    booted.expect("the jailed boot ran")
}

#[test]
fn an_undeclared_process_registers_production_and_says_so_once() {
    let (environment, logs) = boot_declaring("");
    assert_eq!(environment, Environment::Production);
    let event = logs.expect_one(nest_rs_config::TARGET, UNDECLARED);
    assert_eq!(event.level, "info");
    assert_eq!(event.field("declared").as_deref(), Some("false"));
    assert_eq!(event.field("environment").as_deref(), Some("production"));
}

#[test]
fn a_declared_environment_boots_silently() {
    for declared in ["production", "development", "test", "staging"] {
        let (environment, logs) = boot_declaring(declared);
        assert_eq!(environment.as_str(), declared);
        logs.expect_none(nest_rs_config::TARGET, UNDECLARED);
    }
}

#[test]
fn a_test_s_override_or_seed_of_the_environment_stands_in_for_the_one_a_config_load_registers() {
    let hands: [fn(AppBuilder) -> AppBuilder; 3] = [
        |app| app.override_value(Environment::Development),
        |app| app.override_arc(Arc::new(Environment::Development)),
        |app| app.provide(Environment::Development),
    ];
    for hand in hands {
        let (environment, logs) = boot_handed("", hand);
        assert_eq!(environment, Environment::Development);
        logs.expect_none(nest_rs_config::TARGET, UNDECLARED);
    }
}

#[config(namespace = "kiln", from_env = "manual")]
#[derive(Clone, Debug, Default)]
struct KilnConfig {
    heat: Option<u16>,
}

impl Config for KilnConfig {
    fn from_env(env: &ConfigService, base: Self) -> Result<Self> {
        Ok(Self {
            heat: env.parse("HEAT")?.or(base.heat),
        })
    }

    fn resolve(pinned: Option<Self>) -> Result<Self> {
        let pinned = pinned.and_then(|pinned| pinned.heat).unwrap_or_default();
        Ok(Self {
            heat: Some(1000 + pinned),
        })
    }
}

#[module]
struct Kilns;

/// What reads the kiln's config, and so loads it.
#[injectable]
struct Kiln {
    #[inject]
    _config: Arc<KilnConfig>,
}

#[module(providers = [Kiln])]
struct KilnRead;

#[config(namespace = "kiln_vent")]
#[derive(Clone, Debug, Default)]
struct KilnVentConfig {
    open: bool,
}

/// A second reader of a second config, so two loads share one environment.
#[injectable]
struct KilnVent {
    #[inject]
    _config: Arc<KilnVentConfig>,
}

#[module(imports = [KilnRead], providers = [KilnVent])]
struct KilnsRead;

#[module(imports = [ConfigModule::setup::<Kilns, KilnConfig, Unnamed>(KilnConfig { heat: Some(7) })])]
struct KilnPinned;

fn heat<M: Module + 'static>() -> Option<u16> {
    let app = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("test runtime")
        .block_on(async { App::builder().module::<M>().build().await })
        .expect("the kiln boots");
    app.container()
        .get::<KilnConfig>()
        .and_then(|kiln| kiln.heat)
}

#[test]
fn the_boot_resolves_the_default_instance_through_its_config_s_resolve() {
    assert_eq!(heat::<KilnRead>(), Some(1000));
    assert_eq!(heat::<KilnPinned>(), Some(1007));
}

#[config(namespace = "kiln_door")]
#[derive(Clone, Debug, Default)]
struct KilnDoorConfig {
    width: Option<u16>,
}

/// A module reading the door's config on its bare import, written by hand as
/// a binding is.
struct KilnDoorModule;

impl Module for KilnDoorModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, KilnDoorConfig>(builder)
    }
}

#[module(imports = [KilnDoorModule])]
struct KilnDoorRead;

#[module]
struct KilnDoors;

#[module(imports = [ConfigModule::setup::<KilnDoors, KilnDoorConfig, Unnamed>(KilnDoorConfig { width: Some(3) })])]
struct KilnDoorPinned;

/// What reads the door's config, and so loads it.
#[injectable]
struct KilnDoor {
    #[inject]
    _config: Arc<KilnDoorConfig>,
}

#[module(providers = [KilnDoor])]
struct KilnDoorInjected;

/// Generic over what the app fills, so `#[config]` files no load for it.
#[config(namespace = "kiln_batch", from_env = "manual")]
#[derive(Clone, Debug, Default)]
struct KilnBatchConfig<P> {
    #[validate(skip)]
    pieces: Vec<P>,
}

impl<P: Clone + Default + Send + Sync + 'static> Config for KilnBatchConfig<P> {
    fn from_env(_env: &ConfigService, base: Self) -> Result<Self> {
        Ok(base)
    }
}

/// The module owning the batch's config, queueing it as a generic one must be.
struct KilnBatchModule;

impl Module for KilnBatchModule {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<Unnamed, KilnBatchConfig<u8>>(builder)
    }
}

#[injectable]
struct KilnBatch {
    #[inject]
    config: Arc<KilnBatchConfig<u8>>,
}

#[module(providers = [KilnBatch])]
struct KilnBatchInjected;

#[module(imports = [KilnBatchModule], providers = [KilnBatch])]
struct KilnBatchQueued;

#[tokio::test]
async fn a_generic_config_loads_where_a_module_queues_it_and_never_from_an_injection_alone() {
    let app = App::builder()
        .module::<KilnBatchQueued>()
        .build()
        .await
        .expect("the module queues the config its provider injects");
    let batch = app
        .container()
        .get::<KilnBatch>()
        .expect("the provider is held");
    assert!(batch.config.pieces.is_empty());

    let Err(refused) = App::builder().module::<KilnBatchInjected>().build().await else {
        panic!("nothing queued the generic config");
    };
    let unmet = refused
        .downcast_ref::<MissingDependencyError>()
        .unwrap_or_else(|| panic!("not the unmet dependency: {refused:#}"));
    assert!(unmet.dependency.contains("KilnBatchConfig"), "{unmet:?}");
}

#[config(namespace = "kiln_bell")]
#[derive(Clone, Debug, Default)]
struct KilnBellConfig {
    muted: bool,
}

/// A config nested in a config: vocabulary there, whose reader fills it.
#[config(namespace = "kiln_tower", from_env = "manual")]
#[derive(Clone, Debug, Default)]
struct KilnTowerConfig {
    bell: KilnBellConfig,
    spare: Option<KilnBellConfig>,
}

impl Config for KilnTowerConfig {
    fn from_env(env: &ConfigService, base: Self) -> Result<Self> {
        Ok(Self {
            bell: KilnBellConfig::from_env(env, base.bell)?,
            spare: base.spare,
        })
    }
}

/// Whether a host generic over its config is refused holding it by value.
const fn held_by_value_is_refused<C: Config>() -> bool {
    <FieldProbe<C>>::__NESTRS_PROVIDED
}

const _: () = assert!(held_by_value_is_refused::<KilnBellConfig>());

/// No decorator builds it, so what it holds is its author's.
#[derive(Default)]
struct KilnPlan {
    tower: KilnTowerConfig,
}

#[test]
fn a_config_no_decorated_host_holds_is_plain_data() {
    let plan = KilnPlan::default();
    assert!(!plan.tower.bell.muted && plan.tower.spare.is_none());
}

static RUNG: AtomicUsize = AtomicUsize::new(0);

#[hooks]
impl KilnBellConfig {
    #[on_module_init]
    async fn ring(&self) {
        RUNG.fetch_add(1, Ordering::SeqCst);
    }
}

/// What reads the bell's config, and so loads it.
#[injectable]
struct KilnBell {
    #[inject]
    _config: Arc<KilnBellConfig>,
}

#[module(providers = [KilnBell])]
struct KilnBellRead;

#[tokio::test]
async fn a_config_hosts_a_hook_with_no_statement_of_its_own() {
    let app = App::builder()
        .module::<KilnBellRead>()
        .build()
        .await
        .expect("the bell boots");
    app.init().await.expect("the hook runs");
    assert_eq!(RUNG.load(Ordering::SeqCst), 1);
}

/// The refusal `M`'s boot fails with while the door's width does not parse.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn refused<M: Module + 'static>(variable: &str, set: &str) -> anyhow::Error {
    let mut refused = None;
    figment::Jail::expect_with(|jail| {
        jail.set_env(variable, set);
        let booted = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("test runtime")
            .block_on(async { App::builder().module::<M>().build().await });
        refused = booted.err();
        Ok(())
    });
    refused.expect("a value the config refuses fails the boot")
}

#[test]
fn a_config_that_fails_to_read_fails_the_boot_with_its_own_refusal_however_it_is_loaded() {
    let variable = var_name("kiln_door", "WIDTH");
    for (loaded, refused) in [
        ("a bare import", refused::<KilnDoorRead>(&variable, "wide")),
        ("a pin", refused::<KilnDoorPinned>(&variable, "wide")),
        (
            "an injection",
            refused::<KilnDoorInjected>(&variable, "wide"),
        ),
    ] {
        assert!(
            refused
                .to_string()
                .starts_with(&format!("invalid value for {variable}: ")),
            "{loaded}: the variable leads: {refused:#}"
        );
        assert!(
            refused.downcast_ref::<FactoryFailedError>().is_none(),
            "{loaded}: no factory wraps a read: {refused:#}"
        );
        assert!(
            matches!(
                refused.downcast_ref::<ConfigError>(),
                Some(ConfigError::Parse { var, .. }) if *var == variable
            ),
            "{loaded}: the boot's error is the config's own: {refused:#}"
        );
    }
}

#[derive(Clone, Debug, serde::Deserialize, Validate)]
struct Zone {
    #[validate(range(max = 1300))]
    heat: u16,
}

#[config(namespace = "kiln_firing")]
#[derive(Clone, Debug, Default)]
struct KilnFiringConfig {
    #[config(json)]
    passes: Vec<Vec<Zone>>,
}

#[injectable]
struct KilnFiring {
    #[inject]
    _config: Arc<KilnFiringConfig>,
}

#[module(providers = [KilnFiring])]
struct KilnFiringModule;

#[test]
fn a_boot_reads_a_config_from_its_variable_and_refuses_what_its_items_refuse() {
    let variable = var_name("kiln_firing", "PASSES");
    let sent = r#"[[{ "heat": 900 }], [{ "heat": 1200 }, { "heat": 1400 }]]"#;
    let refused = refused::<KilnFiringModule>(&variable, sent).to_string();
    assert!(
        refused.contains(&format!("- passes[1][1].heat ({variable}): range")),
        "{refused}"
    );
    assert!(!refused.contains("1400"), "{refused}");
}
