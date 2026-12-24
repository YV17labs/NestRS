//! Covers `src/namespace.rs` — a namespace belongs to one type.

use std::marker::PhantomData;

use nest_rs_config::__private::{RetiredKey, RetiredKeys};
use nest_rs_config::unclaimed::UNREAD_CONFIG_VARIABLE;
use nest_rs_config::{
    Config, ConfigError, ConfigModule, ConfigService, Namespaced, Result, config, read_for,
    var_name,
};
use nest_rs_core::{Collecting, ContainerBuilder, Instance, Instanced, Module, Registering};
use nest_rs_testing::LogCapture;

use crate::unclaimed::{assert_silent, report};

#[config(namespace = "shared_namespace")]
#[derive(Clone, Debug, Default)]
struct Ports {
    port: Option<u16>,
}

#[config(namespace = "shared_namespace")]
#[derive(Clone, Debug, Default)]
struct Hosts {
    host: Option<String>,
}

fn assert_refused_naming_both(err: ConfigError) {
    let rendered = err.to_string();
    let ConfigError::SharedNamespace {
        namespace,
        declarations,
    } = &err
    else {
        panic!("expected a shared-namespace refusal, got {rendered}");
    };
    assert_eq!(*namespace, "shared_namespace");
    assert_eq!(declarations.len(), 2, "{rendered}");
    assert!(
        declarations.iter().any(|d| d.ends_with("::Ports"))
            && declarations.iter().any(|d| d.ends_with("::Hosts")),
        "both declarations are named: {rendered}",
    );
    assert!(
        !rendered.contains("  "),
        "no source indentation: {rendered:?}"
    );
}

#[test]
fn a_namespace_two_structs_declare_is_refused_at_the_first_read() {
    assert_refused_naming_both(Ports::load().expect_err("the first read is refused"));
}

#[test]
fn and_at_the_read_of_the_other() {
    assert_refused_naming_both(Hosts::load().expect_err("the other read is refused too"));
}

/// A hand-written `Namespaced` files no registry entry, so its own read is
/// where it is refused beside a `#[config]` declaring the same namespace.
#[test]
fn a_hand_written_namespace_is_refused_beside_a_declared_one() {
    #[derive(Clone, Debug, Default)]
    struct Manual;

    impl nest_rs_core::ProviderResidency for Manual {
        const SINGLETON: bool = true;
    }

    impl Namespaced for Manual {
        const NAMESPACE: &'static str = "declared_once";
    }

    impl validator::Validate for Manual {
        fn validate(&self) -> std::result::Result<(), validator::ValidationErrors> {
            Ok(())
        }
    }

    impl Config for Manual {
        fn from_env(_env: &ConfigService, base: Self) -> Result<Self> {
            Ok(base)
        }
    }

    #[config(namespace = "declared_once", from_env = "manual")]
    #[derive(Clone, Debug, Default)]
    struct Declared {
        _token: Option<String>,
    }

    impl Config for Declared {
        fn from_env(_env: &ConfigService, base: Self) -> Result<Self> {
            Ok(base)
        }
    }

    let err = Manual::load().expect_err("refused beside the declared one");
    let rendered = err.to_string();
    assert!(
        rendered.contains("Manual") && rendered.contains("::Declared"),
        "{rendered}"
    );
    Declared::load().expect("the declared one cannot see a type that filed nothing");
}

/// A namespace one type declares is read as before — the refusal is about two.
#[test]
fn a_namespace_one_struct_declares_is_read() {
    #[config(namespace = "declared_alone")]
    #[derive(Clone, Debug, Default)]
    struct Alone {
        token: Option<String>,
    }

    let read = nest_rs_config::read(
        &ConfigService::with_vars("declared_alone", [("TOKEN", "t")]),
        Alone::default(),
    )
    .expect("one declaration reads");
    assert_eq!(read.token.as_deref(), Some("t"));
}

#[config(namespace = "drawer")]
#[derive(Clone, Debug, Default)]
struct DrawerConfig {
    label: Option<String>,
}

/// Reads a key of the name [`DrawerConfig`]'s has, under its own namespace.
#[config(namespace = "cabinet")]
#[derive(Clone, Debug, Default)]
struct CabinetConfig {
    label: Option<String>,
}

nest_rs_core::inventory::submit! {
    RetiredKeys::under("cabinet", &[RetiredKey::refused("SEAL", "LABEL", "a fixture's policy")])
}

/// What a package's binding of `drawer` to its own lock port would declare.
#[config(namespace = "drawer__lock")]
#[derive(Clone, Debug, Default)]
struct DrawerLockConfig {
    lease: Option<u16>,
}

#[nest_rs_core::instance]
struct Lock;

#[nest_rs_core::instance]
struct Annex;

mod left {
    #[nest_rs_core::instance]
    pub(super) struct Twin;
}

mod right {
    #[nest_rs_core::instance]
    pub(super) struct Twin;
}

/// The drawers of one instance, read from its environment as a bare import reads.
struct Drawers<I>(PhantomData<fn() -> I>);

impl<I: Instance> Module for Drawers<I> {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        ConfigModule::provide_feature::<I, DrawerConfig>(builder)
    }
}

#[nest_rs_core::module(imports = [Drawers<Lock>])]
struct LockDrawer;

#[nest_rs_core::module(imports = [Drawers<left::Twin>])]
struct TwinDrawer;

/// The boot of `M` refused as a shared instance: its marker, its namespace and
/// the claims beside it, then the sentence.
fn shared_instance<M: Module + 'static>() -> (&'static str, String, Vec<&'static str>, String) {
    let booted = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("test runtime")
        .block_on(nest_rs_core::App::builder().module::<M>().build());
    let Err(error) = booted else {
        panic!("an instance sharing its namespace must not boot");
    };
    let refused = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<ConfigError>())
        .unwrap_or_else(|| panic!("expected a shared-instance refusal, got {error:#}"));
    shared(refused)
}

/// What a shared-instance refusal names, then its sentence.
fn shared(refused: &ConfigError) -> (&'static str, String, Vec<&'static str>, String) {
    let ConfigError::SharedInstance {
        instance,
        namespace,
        claims,
    } = refused
    else {
        panic!("expected a shared-instance refusal, got {refused}");
    };
    (
        instance,
        namespace.clone(),
        claims.clone(),
        refused.to_string(),
    )
}

/// A package binding `drawer` to its own lock port declares `drawer__lock`, a
/// word no reserved list can know: the instance `Lock` would read its variables.
#[test]
fn an_instance_whose_namespace_a_linked_config_declares_is_refused() {
    let (instance, namespace, claims, rendered) = shared_instance::<LockDrawer>();
    assert!(instance.ends_with("::Lock"), "{rendered}");
    assert_eq!(namespace, "drawer__lock");
    assert_eq!(claims.len(), 1, "{rendered}");
    assert!(claims[0].ends_with("::DrawerLockConfig"), "{rendered}");
    assert!(rendered.ends_with("Rename the instance."), "{rendered}");
    DrawerLockConfig::load().expect("the config keeps its own namespace");
}

/// Two crates each declaring `Twin` read one name: the variables under
/// `drawer__twin` could not say which they configure.
#[test]
fn two_markers_reading_one_name_are_refused_at_first_use() {
    let (instance, namespace, claims, rendered) = shared_instance::<TwinDrawer>();
    assert!(instance.ends_with("left::Twin"), "{rendered}");
    assert_eq!(namespace, "drawer__twin");
    assert_eq!(claims.len(), 1, "{rendered}");
    assert!(claims[0].ends_with("right::Twin"), "{rendered}");
}

/// A read by hand makes no boot, so it holds the marker itself: whatever its
/// reader's namespace, the marker's own refusal comes before the reader's.
#[test]
fn a_shared_instance_is_refused_at_a_read_by_hand_before_its_reader_is_judged() {
    fn refused<I: Instance>(reader: &str) -> ConfigError {
        read_for::<I, _>(
            &ConfigService::with_vars(reader, [("LABEL", "kept")]),
            DrawerConfig::default(),
        )
        .map(drop)
        .expect_err("a shared instance is refused")
    }

    for reader in ["drawer__lock", "drawer"] {
        let (instance, namespace, claims, rendered) = shared(&refused::<Lock>(reader));
        assert!(instance.ends_with("::Lock"), "{rendered}");
        assert_eq!(namespace, "drawer__lock");
        assert!(claims[0].ends_with("::DrawerLockConfig"), "{rendered}");
    }
    for reader in ["drawer__twin", "drawer"] {
        let (instance, namespace, claims, rendered) = shared(&refused::<left::Twin>(reader));
        assert!(instance.ends_with("left::Twin"), "{rendered}");
        assert_eq!(namespace, "drawer__twin");
        assert!(claims[0].ends_with("right::Twin"), "{rendered}");
    }
}

/// `C` over its default, read by hand through a reader of `namespace` holding
/// `key` alone.
fn read_under<C: Config>(namespace: &str, key: &str, value: &str) -> Result<C> {
    nest_rs_config::read(
        &ConfigService::with_vars(namespace, [(key, value)]),
        C::default(),
    )
}

/// A namespace is one whatever case a reader was built with: no name it asks for
/// differs, so nothing that judges a namespace tells the case apart.
#[test]
fn a_reader_built_in_another_case_is_its_config_s_own() {
    let env = ConfigService::with_vars("DRAWER", [("LABEL", "kept")]);
    assert_eq!(env.namespace(), "drawer");
    let drawer =
        nest_rs_config::read(&env, DrawerConfig::default()).expect("the reader is its own");
    assert_eq!(drawer.label.as_deref(), Some("kept"));
}

#[test]
fn a_hand_written_namespace_with_capitals_still_loads() {
    #[derive(Clone, Debug, Default)]
    struct Capitals;

    impl nest_rs_core::ProviderResidency for Capitals {
        const SINGLETON: bool = true;
    }

    impl Namespaced for Capitals {
        const NAMESPACE: &'static str = "HandWritten";
    }

    impl validator::Validate for Capitals {
        fn validate(&self) -> std::result::Result<(), validator::ValidationErrors> {
            Ok(())
        }
    }

    impl Config for Capitals {
        fn from_env(_env: &ConfigService, base: Self) -> Result<Self> {
            Ok(base)
        }
    }

    Capitals::load().expect("its own load reads it");
}

/// The config, the reader's namespace and the one it is filled from, as a
/// foreign-namespace refusal names them.
fn foreign(error: ConfigError) -> (&'static str, String, String) {
    match error {
        ConfigError::ForeignNamespace {
            config,
            namespace,
            own,
        } => (config, namespace, own),
        other => panic!("expected a foreign-namespace refusal, got {other}"),
    }
}

/// A misspelled namespace, another config's and a named instance's are refused
/// alike, whatever their reader holds.
#[test]
fn a_config_read_through_a_reader_of_another_namespace_is_refused_naming_both() {
    for reader in ["drawr", "shared_namespace", "drawer__annex"] {
        let error = read_under::<DrawerConfig>(reader, "LABEL", "kept")
            .expect_err("a reader of another namespace is refused");
        let rendered = error.to_string();
        let (config, namespace, own) = foreign(error);
        assert!(config.ends_with("::DrawerConfig"), "{rendered}");
        assert_eq!(namespace, reader);
        assert_eq!(own, "drawer");
        assert!(
            rendered.contains(&format!("`{reader}`")) && rendered.contains("`drawer`"),
            "both namespaces are named: {rendered}",
        );
        assert!(!rendered.contains("kept"), "no value is said: {rendered}");
    }
}

/// The refusal runs before anything is read: a reader of the environment leaves
/// nothing claimed or recorded under the foreign namespace, so the report run by
/// the next read says nothing of it, and no retired key's refusal comes first.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_foreign_reader_is_refused_before_anything_is_read_or_reported() {
    figment::Jail::expect_with(|jail| {
        let label = var_name("cabinet", "LABEL");
        let stray = var_name("cabinet", "LABLE");
        jail.set_env(&label, "kept");
        jail.set_env(&stray, "kept");
        let logs = LogCapture::install();

        let error = nest_rs_config::read(
            &ConfigService::for_namespace("cabinet"),
            DrawerConfig::default(),
        )
        .expect_err("a reader of another namespace is refused");
        foreign(error);
        assert_silent(&logs, &stray);

        DrawerConfig::load().expect("its own load reads");
        assert_silent(&logs, &stray);

        let cabinet = CabinetConfig::load().expect("the variable is claimed by no other config");
        assert_eq!(cabinet.label.as_deref(), Some("kept"));
        report(&logs, UNREAD_CONFIG_VARIABLE, &stray);
        Ok(())
    });

    let retired = read_under::<CabinetConfig>("cabinet", "SEAL", "kept").map(drop);
    assert!(
        matches!(retired, Err(ConfigError::Retired { .. })),
        "its own reader refuses the retired key: {retired:?}",
    );
    foreign(
        read_under::<DrawerConfig>("cabinet", "SEAL", "kept")
            .expect_err("a reader of another namespace is refused"),
    );
}

/// The marker says which instance is filled: its name sits after the first
/// segment, never after the last, and the default instance's reader is another's.
#[test]
fn a_named_instance_is_read_through_a_reader_of_its_own_namespace_alone() {
    let drawer: Instanced<Annex, DrawerConfig> = read_for::<Annex, _>(
        &ConfigService::with_vars("drawer__annex", [("LABEL", "t")]),
        DrawerConfig::default(),
    )
    .expect("the instance's own reader reads");
    assert_eq!(drawer.label.as_deref(), Some("t"));
    let lock: Instanced<Annex, DrawerLockConfig> = read_for::<Annex, _>(
        &ConfigService::with_vars("drawer__annex__lock", [("LEASE", "4")]),
        DrawerLockConfig::default(),
    )
    .expect("the instance's own reader of a binding reads");
    assert_eq!(lock.lease, Some(4));

    let default = read_for::<Annex, _>(
        &ConfigService::with_vars("drawer", [("LABEL", "t")]),
        DrawerConfig::default(),
    )
    .map(drop);
    let trailing = read_for::<Annex, _>(
        &ConfigService::with_vars("drawer__lock__annex", [("LEASE", "4")]),
        DrawerLockConfig::default(),
    )
    .map(drop);
    for (refused, reader, instance_s) in [
        (default, "drawer", "drawer__annex"),
        (trailing, "drawer__lock__annex", "drawer__annex__lock"),
    ] {
        let (_, namespace, own) = foreign(refused.expect_err("another instance's reader"));
        assert_eq!((namespace.as_str(), own.as_str()), (reader, instance_s));
    }
}
