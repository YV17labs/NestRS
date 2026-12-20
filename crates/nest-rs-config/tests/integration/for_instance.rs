//! Covers `src/for_instance.rs` — a module opened once per instance reads one
//! namespace per instance, pins each instance's config apart, cuts a pinned
//! instance alone off the `.env` files, and takes a seed under its marker.

use std::marker::PhantomData;
use std::sync::Arc;

use nest_rs_config::unclaimed::SHADOWED_CONFIG_VARIABLE;
use nest_rs_config::{
    ConfigModule, ConfigService, ConfigSetup, ForInstance, MapSource, config, read_for, var_name,
};
use nest_rs_core::{
    App, AppBuilder, Collecting, ContainerBuilder, Instance, Instanced, Module, Registering,
    Unnamed, instance, module,
};
use nest_rs_testing::LogCapture;

use crate::unclaimed::{assert_silent, report};

#[config(namespace = "shelf")]
#[derive(Clone, Debug, Default)]
struct ShelfConfig {
    #[validate(range(min = 1))]
    slots: Option<u16>,
}

/// A module opened once per instance, written by hand as a binding is.
struct ShelfModule<I = Unnamed>(PhantomData<fn() -> I>);

impl<I: Instance> Module for ShelfModule<I> {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<I, ShelfConfig>(builder)
    }
}

impl ShelfModule {
    fn for_root<I: Instance>(
        config: impl Into<ForInstance<I, ShelfConfig>>,
    ) -> ConfigSetup<ShelfModule<I>, ShelfConfig, I> {
        ConfigModule::setup(config)
    }
}

#[instance]
struct Cache;

#[instance]
struct Archive;

fn pinned(slots: u16) -> ShelfConfig {
    ShelfConfig { slots: Some(slots) }
}

#[module(imports = [ShelfModule, ShelfModule<Cache>])]
struct BothRead;

#[module(imports = [ShelfModule::for_root(pinned(2)), ShelfModule::for_root((Cache, pinned(3)))])]
struct BothPinned;

#[module(imports = [ShelfModule::for_root((Cache, pinned(3))), ShelfModule::for_root((Cache, pinned(4)))])]
struct CachePinnedTwice;

#[module(imports = [ShelfModule<Cache>])]
struct CacheBare;

/// `cache` read bare beside `archive` pinned with nothing set, as an app pins
/// one field and leaves the others to `..Default::default()`.
#[module(imports = [ShelfModule<Cache>, ShelfModule::for_root((Archive, ShelfConfig::default()))])]
struct CacheBareArchivePinned;

/// Boot `M` inside a jail holding `vars`, answering the app or its refusal.
fn boot<M: Module + 'static>(vars: &[(String, &str)]) -> std::result::Result<App, String> {
    boot_beside::<M>("", vars)
}

/// [`boot`], beside a `.env` file holding `dotenv` when it holds anything.
fn boot_beside<M: Module + 'static>(
    dotenv: &str,
    vars: &[(String, &str)],
) -> std::result::Result<App, String> {
    boot_with::<M>(dotenv, vars, |builder| builder)
}

/// [`boot`], beside a `.env` file holding `dotenv` when it holds anything, on
/// the builder `seed` returns.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn boot_with<M: Module + 'static>(
    dotenv: &str,
    vars: &[(String, &str)],
    seed: impl FnOnce(AppBuilder) -> AppBuilder,
) -> std::result::Result<App, String> {
    let mut booted = None;
    figment::Jail::expect_with(|jail| {
        if !dotenv.is_empty() {
            jail.create_file(".env", dotenv)?;
        }
        for (name, value) in vars {
            jail.set_env(name, value);
        }
        let app = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("test runtime")
            .block_on(async { seed(App::builder().module::<M>()).build().await })
            .map_err(|error| format!("{error:#}"));
        booted = Some(app);
        Ok(())
    });
    booted.expect("the jailed boot ran")
}

/// A `.env` file setting both instances' slots.
fn both_in_dotenv() -> String {
    format!(
        "{}=7\n{}=8\n",
        var_name("shelf__cache", "SLOTS"),
        var_name("shelf__archive", "SLOTS")
    )
}

/// What `main` loads for `cache` through a store of its own, as the docs' source
/// page does.
fn cache_from_a_store() -> Instanced<Cache, ShelfConfig> {
    let store = MapSource::from_iter([(var_name("shelf__cache", "SLOTS"), "3")]);
    let env = ConfigService::with_source("shelf__cache", Arc::new(store));
    read_for::<Cache, _>(&env, ShelfConfig::default()).expect("reads the store")
}

/// The process setting both instances' slots.
fn both_on_the_process() -> [(String, &'static str); 2] {
    [
        (var_name("shelf", "SLOTS"), "5"),
        (var_name("shelf__cache", "SLOTS"), "7"),
    ]
}

fn slots<T: std::borrow::Borrow<ShelfConfig>>(held: Option<Arc<T>>) -> Option<u16> {
    held.and_then(|held| (*held).borrow().slots)
}

#[test]
fn each_instance_reads_its_own_namespace_vendor_first() {
    let app = boot::<BothRead>(&[
        (var_name("shelf", "SLOTS"), "5"),
        (var_name("shelf__cache", "SLOTS"), "7"),
    ])
    .expect("both instances boot");
    let container = app.container();
    assert_eq!(slots(container.get::<ShelfConfig>()), Some(5));
    assert_eq!(
        slots(container.get::<Instanced<Cache, ShelfConfig>>()),
        Some(7)
    );
}

#[test]
fn a_typed_import_reads_its_instance_bare() {
    let app = boot::<CacheBare>(&[(var_name("shelf__cache", "SLOTS"), "9")])
        .expect("the bare instance boots");
    assert_eq!(
        slots(app.container().get::<Instanced<Cache, ShelfConfig>>()),
        Some(9)
    );
    assert!(app.container().get::<ShelfConfig>().is_none());
}

#[test]
fn a_validation_refusal_names_the_namespace_the_instance_read() {
    let refused = boot::<BothRead>(&[(var_name("shelf__cache", "SLOTS"), "0")])
        .err()
        .expect("zero slots is refused");
    assert!(
        refused.contains(&format!(
            "configuration validation failed for `{}`",
            var_name("shelf__cache", "*")
        )),
        "{refused}"
    );
    assert!(
        refused.contains(&format!(
            "slots ({}): range",
            var_name("shelf__cache", "SLOTS")
        )),
        "{refused}"
    );
}

#[test]
fn one_pin_per_instance_boots_both() {
    let app = boot::<BothPinned>(&[]).expect("a pin per instance is no contest");
    let container = app.container();
    assert_eq!(slots(container.get::<ShelfConfig>()), Some(2));
    assert_eq!(
        slots(container.get::<Instanced<Cache, ShelfConfig>>()),
        Some(3)
    );
}

#[test]
fn two_pins_for_one_instance_contest() {
    let refused = boot::<CachePinnedTwice>(&[])
        .err()
        .expect("two pins of one instance fail the boot");
    assert!(refused.contains("contested declaration"), "{refused}");
    assert!(
        refused.contains("contested declaration: `Instanced<Cache, ShelfConfig>`"),
        "the key names its instance: {refused}"
    );
}

/// A pin cuts its own instance's namespace off the `.env` files, the field it
/// left at its default included, and a bare instance beside it reads the file.
#[test]
fn a_dotenv_file_fills_a_bare_instance_and_no_field_of_a_pinned_one() {
    let logs = LogCapture::install();
    let app =
        boot_beside::<CacheBareArchivePinned>(&both_in_dotenv(), &[]).expect("both instances boot");
    let container = app.container();
    assert_eq!(
        slots(container.get::<Instanced<Cache, ShelfConfig>>()),
        Some(7),
        "the bare instance reads the file"
    );
    let archive = container.get::<Instanced<Archive, ShelfConfig>>();
    assert!(archive.is_some(), "the pinned instance holds its config");
    assert_eq!(
        slots(archive),
        None,
        "the file fills no field of the pinned instance"
    );

    let archive = var_name("shelf__archive", "SLOTS");
    let shadowed = report(&logs, SHADOWED_CONFIG_VARIABLE, &archive);
    assert_eq!(
        shadowed.field("namespace").as_deref(),
        Some("shelf__archive")
    );
    assert_silent(&logs, &var_name("shelf__cache", "SLOTS"));
}

#[test]
fn the_process_fills_the_field_a_pinned_instance_left_at_its_default() {
    let app = boot_beside::<CacheBareArchivePinned>(
        &both_in_dotenv(),
        &[(var_name("shelf__archive", "SLOTS"), "9")],
    )
    .expect("both instances boot");
    let container = app.container();
    assert_eq!(
        slots(container.get::<Instanced<Archive, ShelfConfig>>()),
        Some(9)
    );
    assert_eq!(
        slots(container.get::<Instanced<Cache, ShelfConfig>>()),
        Some(7)
    );
}

#[test]
fn a_seed_under_its_marker_is_the_named_instance_s_config() {
    let app = boot_with::<BothRead>("", &both_on_the_process(), |builder| {
        builder.provide(cache_from_a_store())
    })
    .expect("both instances boot");
    let container = app.container();
    assert_eq!(
        slots(container.get::<Instanced<Cache, ShelfConfig>>()),
        Some(3)
    );
    assert_eq!(slots(container.get::<ShelfConfig>()), Some(5));
}

/// Seeded bare, what `main` read for `cache` lands on the default instance,
/// and `cache` reads its variables as if nothing were seeded.
#[test]
fn a_bare_seed_is_the_default_instance_s_and_the_named_one_reads_its_variables() {
    let app = boot_with::<BothRead>("", &both_on_the_process(), |builder| {
        builder.provide(cache_from_a_store().into_inner())
    })
    .expect("both instances boot");
    let container = app.container();
    assert_eq!(slots(container.get::<ShelfConfig>()), Some(3));
    assert_eq!(
        slots(container.get::<Instanced<Cache, ShelfConfig>>()),
        Some(7)
    );
}

/// The marker's own declaration is told from a twin by its type, not its path,
/// which leaves out the function it is declared in.
#[test]
fn a_marker_declared_inside_a_function_reads_its_own_namespace() {
    #[instance]
    struct Local;

    #[module(imports = [ShelfModule<Local>])]
    struct LocalRead;

    let app = boot::<LocalRead>(&[(var_name("shelf__local", "SLOTS"), "4")])
        .expect("a marker is no twin of itself");
    assert_eq!(
        slots(app.container().get::<Instanced<Local, ShelfConfig>>()),
        Some(4)
    );
}
