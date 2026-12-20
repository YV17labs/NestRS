//! A third party's `ConfigSource` read through the public surface, each config
//! loaded as `main` loads it, with `read`: which of its tiers a pinned base holds
//! against, under a reader narrowed with `over_pinned` and under one that is not,
//! the process read over what a store answered and the report that read runs, one
//! store shared between two readers, and what the boot's own load reads beside a
//! source.

use std::collections::HashMap;
use std::sync::Arc;

use nest_rs_config::unclaimed::{SHADOWED_CONFIG_VARIABLE, UNREAD_CONFIG_VARIABLE};
use nest_rs_config::{
    Config, ConfigError, ConfigService, ConfigSource, Environment, Field, MapSource, config,
    load_cascade, read, var_name,
};
use nest_rs_testing::LogCapture;

use crate::unclaimed::{assert_silent, report};

#[config(namespace = "source_tiers")]
#[derive(Clone, Debug)]
struct PoolConfig {
    max_connections: u32,
    min_connections: u32,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            max_connections: 10,
            min_connections: 1,
        }
    }
}

#[config(namespace = "source_shared")]
#[derive(Clone, Debug, Default)]
struct LabelConfig {
    label: String,
}

/// What `main` pins.
fn pinned() -> PoolConfig {
    PoolConfig {
        max_connections: 50,
        min_connections: 2,
    }
}

/// A store with two tiers, as `EnvSource` has the process over the `.env` files.
struct TwoTiers {
    deployment: HashMap<String, String>,
    committed: HashMap<String, String>,
}

impl TwoTiers {
    fn new(deployment: &[(&str, &str)], committed: &[(&str, &str)]) -> Arc<Self> {
        let named = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(key, value)| (var_name("source_tiers", key), (*value).to_owned()))
                .collect()
        };
        Arc::new(Self {
            deployment: named(deployment),
            committed: named(committed),
        })
    }
}

impl ConfigSource for TwoTiers {
    fn get(&self, var: &str) -> Option<String> {
        self.get_from_deployment(var)
            .or_else(|| self.committed.get(var).cloned())
    }

    fn get_from_deployment(&self, var: &str) -> Option<String> {
        self.deployment.get(var).cloned()
    }
}

#[test]
fn a_pinned_base_holds_against_a_lower_tier_and_yields_to_the_deployment_under_over_pinned() {
    let source = TwoTiers::new(&[("MIN_CONNECTIONS", "4")], &[("MAX_CONNECTIONS", "5")]);
    let env = ConfigService::with_source("source_tiers", source).over_pinned();
    let pool = read(&env, pinned()).expect("reads from the source");
    assert_eq!(pool.max_connections, 50);
    assert_eq!(pool.min_connections, 4);
}

#[test]
fn a_reader_not_narrowed_reads_the_lower_tier_over_its_base() {
    let source = TwoTiers::new(&[], &[("MAX_CONNECTIONS", "5")]);
    let env = ConfigService::with_source("source_tiers", source);
    let pool = read(&env, pinned()).expect("reads from the source");
    assert_eq!(pool.max_connections, 5);
    assert_eq!(pool.min_connections, 2);
}

#[test]
fn a_source_at_the_default_tier_outranks_a_pinned_base_key_by_key() {
    let source = MapSource::from_iter([(var_name("source_tiers", "MAX_CONNECTIONS"), "5")]);
    let env = ConfigService::with_source("source_tiers", Arc::new(source)).over_pinned();
    let pool = read(&env, pinned()).expect("reads from the source");
    assert_eq!(pool.max_connections, 5);
    assert_eq!(pool.min_connections, 2);
}

/// `PoolConfig` as the docs' `main` reads it: the store, then the process over
/// what the store answered.
fn over_the_store(store: MapSource) -> nest_rs_config::Result<PoolConfig> {
    let env = ConfigService::with_source("source_tiers", Arc::new(store));
    let stored = read(&env, PoolConfig::default())?;
    let env = ConfigService::for_namespace("source_tiers").over_pinned();
    read(&env, stored)
}

/// A store of `source_tiers` holding five connections at most, three at least.
fn stocked() -> MapSource {
    MapSource::from_iter([
        (var_name("source_tiers", "MAX_CONNECTIONS"), "5"),
        (var_name("source_tiers", "MIN_CONNECTIONS"), "3"),
    ])
}

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn the_process_read_over_what_a_store_answered_moves_the_fields_it_sets() {
    figment::Jail::expect_with(|jail| {
        let pool = over_the_store(stocked()).expect("reads the store");
        assert_eq!((pool.max_connections, pool.min_connections), (5, 3));

        jail.set_env(var_name("source_tiers", "MAX_CONNECTIONS"), "7");
        jail.set_env(var_name("source_tiers", "MIN_CONNECTIONS"), "");
        let pool = over_the_store(stocked()).expect("reads both");
        assert_eq!(pool.max_connections, 7);
        assert_eq!(pool.min_connections, 3, "a blank variable sets nothing");
        Ok(())
    });
    figment::Jail::expect_with(|jail| {
        jail.create_file("mounted", "9\n")?;
        jail.set_env(var_name("source_tiers", "MAX_CONNECTIONS_FILE"), "mounted");
        let pool = over_the_store(stocked()).expect("reads both");
        assert_eq!(pool.max_connections, 9);
        Ok(())
    });
}

/// The file is published to the process too, as `#[nest_rs::main]` does before
/// `main`: its value is still no deployment's.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn no_dotenv_file_outranks_the_store_and_its_key_is_said_shadowed() {
    figment::Jail::expect_with(|jail| {
        let max = var_name("source_tiers", "MAX_CONNECTIONS");
        jail.create_file(".env", &format!("{max}=9\n"))?;
        load_cascade(std::path::Path::new("."), Environment::Production);
        let logs = LogCapture::install();

        let pool = over_the_store(stocked()).expect("reads both");
        assert_eq!(pool.max_connections, 5);
        let shadowed = report(&logs, SHADOWED_CONFIG_VARIABLE, &max);
        assert_eq!(shadowed.field("namespace").as_deref(), Some("source_tiers"));

        let env = ConfigService::for_namespace("source_tiers");
        let pool = read(&env, pool).expect("reads the environment");
        assert_eq!(pool.max_connections, 9, "a reader not narrowed reads it");
        Ok(())
    });
}

/// The store's read says nothing of the environment; the process's runs the
/// report the boot runs.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_misspelled_variable_on_the_process_is_named_by_the_read_over_the_store() {
    figment::Jail::expect_with(|jail| {
        let typo = var_name("source_tiers", "MAX_CONECTIONS");
        jail.set_env(&typo, "50");
        let logs = LogCapture::install();

        let env = ConfigService::with_source("source_tiers", Arc::new(stocked()));
        let stored = read(&env, PoolConfig::default()).expect("reads the store");
        assert_eq!(stored.max_connections, 5);
        assert_silent(&logs, &typo);

        let env = ConfigService::for_namespace("source_tiers").over_pinned();
        let pool = read(&env, stored).expect("reads the process");
        assert_eq!(pool.max_connections, 5);
        let unread = report(&logs, UNREAD_CONFIG_VARIABLE, &typo);
        assert_eq!(unread.level, "warn");
        assert_eq!(unread.field("namespace").as_deref(), Some("source_tiers"));
        Ok(())
    });
}

/// An address no default holds, refused where the read leaves it empty.
fn required(env: &ConfigService, field: Field, base: String) -> nest_rs_config::Result<String> {
    match env.get(field.key())? {
        Some(read) => Ok(read),
        None if base.is_empty() => Err(ConfigError::unset(
            env.namespace(),
            field.key(),
            "no default names an address",
        )),
        None => Ok(base),
    }
}

#[config(namespace = "source_required")]
#[derive(Clone, Debug, Default)]
struct AddressConfig {
    #[config(with = required)]
    url: String,
    label: String,
}

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_value_the_overlay_requires_set_on_the_process_alone_is_refused_by_the_read_of_the_store() {
    figment::Jail::expect_with(|jail| {
        let url = var_name("source_required", "URL");
        let label = var_name("source_required", "LABEL");
        jail.set_env(&url, "tcp://process");

        let store = MapSource::from_iter([(label.clone(), "stored")]);
        let env = ConfigService::with_source("source_required", Arc::new(store));
        let refused = read(&env, AddressConfig::default()).expect_err("the store names no address");
        assert!(
            refused.to_string().contains(&format!("{url}: must be set")),
            "{refused}",
        );

        let store = MapSource::from_iter([(url, "tcp://store"), (label, "stored")]);
        let env = ConfigService::with_source("source_required", Arc::new(store));
        let stored = read(&env, AddressConfig::default()).expect("the store names one");
        let env = ConfigService::for_namespace("source_required").over_pinned();
        let address = read(&env, stored).expect("reads the process");
        assert_eq!(address.url, "tcp://process");
        assert_eq!(address.label, "stored");
        Ok(())
    });
}

/// One store, shared as it is: each reader asks it for the names of its own
/// namespace alone, so nothing routes between them.
#[test]
fn a_store_shared_between_readers_answers_each_config_from_its_own_namespace() {
    let source: Arc<dyn ConfigSource> = Arc::new(MapSource::from_iter([
        (var_name("source_tiers", "MAX_CONNECTIONS"), "5"),
        (var_name("source_shared", "LABEL"), "stored"),
    ]));
    let env = ConfigService::with_source("source_tiers", Arc::clone(&source));
    let pool = read(&env, PoolConfig::default()).expect("reads the store");
    let env = ConfigService::with_source("source_shared", Arc::clone(&source));
    let label = read(&env, LabelConfig::default()).expect("reads the store");
    assert_eq!(pool.max_connections, 5);
    assert_eq!(pool.min_connections, 1);
    assert_eq!(label.label, "stored");
}

/// A source answers the reader holding it alone: the load the boot runs for
/// the same config reads the environment, whatever the source holds.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn the_boots_load_reads_the_environment_beside_a_reader_holding_a_source() {
    figment::Jail::expect_with(|jail| {
        let max = var_name("source_tiers", "MAX_CONNECTIONS");
        jail.set_env(&max, "7");
        let source = MapSource::from_iter([(max, "5")]);
        let env = ConfigService::with_source("source_tiers", Arc::new(source));
        let by_hand = read(&env, PoolConfig::default()).expect("reads the source");
        assert_eq!(by_hand.max_connections, 5);
        let by_the_boot = PoolConfig::load().expect("reads the environment");
        assert_eq!(by_the_boot.max_connections, 7);
        Ok(())
    });
}
