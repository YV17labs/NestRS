//! A third party's `ConfigSource` read through the public surface: which of its
//! tiers a pinned base holds against, under a reader narrowed with
//! `over_pinned` and under one that is not, what keeps the deployment's
//! variables over a store, a source routing by namespace, and what the boot's
//! own load reads beside a source.

use std::collections::HashMap;
use std::sync::Arc;

use nest_rs_config::{
    Config, ConfigService, ConfigSource, Environment, MapSource, config, load_cascade, var_name,
};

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

/// The wrappers the docs' `vault` crate exports, built from outside their
/// module as the docs' `main` builds them: a private field stops the suite
/// compiling.
mod vault {
    use nest_rs_config::{ConfigSource, EnvSource, MapSource, var_name};

    /// A store under the deployment's variables, as the docs' `Layered` is.
    pub(super) struct Layered(pub(super) MapSource);

    impl ConfigSource for Layered {
        fn get(&self, var: &str) -> Option<String> {
            self.get_from_deployment(var).or_else(|| self.0.get(var))
        }

        fn get_from_deployment(&self, var: &str) -> Option<String> {
            EnvSource.get_from_deployment(var)
        }

        fn in_deployment(&self, var: &str) -> bool {
            EnvSource.in_deployment(var)
        }
    }

    /// A store answering for its own namespace and the environment for the
    /// rest, as the docs' `Dispatch` is.
    pub(super) struct Dispatch(pub(super) MapSource);

    impl ConfigSource for Dispatch {
        fn get(&self, var: &str) -> Option<String> {
            let from_store = ["source_routed"]
                .into_iter()
                .any(|namespace| var.starts_with(&var_name(namespace, "")));
            if from_store {
                self.0.get(var)
            } else {
                EnvSource.get(var)
            }
        }
    }
}

/// What `KEY` reads through [`vault::Layered`] over a store holding it as `stored`.
fn layered(stored: &str) -> Option<String> {
    let store = MapSource::from_iter([(var_name("source_layers", "KEY"), stored)]);
    ConfigService::with_source("source_layers", Arc::new(vault::Layered(store)))
        .get("KEY")
        .expect("one spelling answers")
}

#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_layered_source_lets_either_spelling_on_the_process_hide_the_store() {
    let key = var_name("source_layers", "KEY");
    figment::Jail::expect_with(|jail| {
        assert_eq!(layered("stored").as_deref(), Some("stored"));

        jail.create_file("mounted", "from the mounted file\n")?;
        jail.set_env(var_name("source_layers", "KEY_FILE"), "mounted");
        assert_eq!(layered("stored").as_deref(), Some("from the mounted file"));
        Ok(())
    });
    figment::Jail::expect_with(|jail| {
        jail.set_env(&key, "deployed");
        assert_eq!(layered("stored").as_deref(), Some("deployed"));

        jail.set_env(&key, "");
        assert_eq!(layered("stored"), None, "a blank variable unsets the key");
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
fn a_layered_source_lets_no_dotenv_file_outrank_the_store() {
    figment::Jail::expect_with(|jail| {
        let key = var_name("source_layers", "KEY");
        jail.create_file(".env", &format!("{key}=committed\n"))?;
        load_cascade(std::path::Path::new("."), Environment::Production);
        assert_eq!(layered("stored").as_deref(), Some("stored"));
        Ok(())
    });
}

/// The process names both keys: the routed namespace still answers from the
/// store alone, and the other from the environment.
#[test]
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn a_dispatching_source_answers_its_namespace_from_the_store_and_the_rest_from_the_environment() {
    figment::Jail::expect_with(|jail| {
        let routed = var_name("source_routed", "KEY");
        jail.set_env(&routed, "deployed");
        jail.set_env(var_name("source_elsewhere", "KEY"), "deployed");
        let source: Arc<dyn ConfigSource> =
            Arc::new(vault::Dispatch(MapSource::from_iter([(routed, "stored")])));
        let read = |namespace: &str| {
            ConfigService::with_source(namespace, Arc::clone(&source))
                .get("KEY")
                .expect("one spelling answers")
        };
        assert_eq!(read("source_routed").as_deref(), Some("stored"));
        assert_eq!(read("source_elsewhere").as_deref(), Some("deployed"));
        Ok(())
    });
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
        let by_hand = PoolConfig::from_env(&env, PoolConfig::default()).expect("reads the source");
        assert_eq!(by_hand.max_connections, 5);
        let by_the_boot = PoolConfig::load().expect("reads the environment");
        assert_eq!(by_the_boot.max_connections, 7);
        Ok(())
    });
}
