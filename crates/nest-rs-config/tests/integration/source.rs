//! A third party's `ConfigSource` read through the public surface: which of its
//! tiers a pinned base holds against, under a reader narrowed with
//! `over_pinned` and under one that is not.

use std::collections::HashMap;
use std::sync::Arc;

use nest_rs_config::{Config, ConfigService, ConfigSource, MapSource, config, var_name};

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
    let pool = PoolConfig::from_env(&env, pinned()).expect("reads from the source");
    assert_eq!(pool.max_connections, 50);
    assert_eq!(pool.min_connections, 4);
}

#[test]
fn a_reader_not_narrowed_reads_the_lower_tier_over_its_base() {
    let source = TwoTiers::new(&[], &[("MAX_CONNECTIONS", "5")]);
    let env = ConfigService::with_source("source_tiers", source);
    let pool = PoolConfig::from_env(&env, pinned()).expect("reads from the source");
    assert_eq!(pool.max_connections, 5);
    assert_eq!(pool.min_connections, 2);
}

#[test]
fn a_source_at_the_default_tier_outranks_a_pinned_base_key_by_key() {
    let source = MapSource::from_iter([(var_name("source_tiers", "MAX_CONNECTIONS"), "5")]);
    let env = ConfigService::with_source("source_tiers", Arc::new(source)).over_pinned();
    let pool = PoolConfig::from_env(&env, pinned()).expect("reads from the source");
    assert_eq!(pool.max_connections, 5);
    assert_eq!(pool.min_connections, 2);
}
