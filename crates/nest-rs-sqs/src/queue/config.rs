//! [`SqsQueueConfig`] — the queue binding's lease: `<PREFIX>_SQS__QUEUE__*`.

use std::time::Duration;

use nest_rs_config::{Bound, DurationBounds, Floor, config};

/// The default lease, in seconds: SQS's own default visibility timeout.
const DEFAULT_LEASE_SECS: u64 = 30;

const LEASE: DurationBounds = DurationBounds::secs(
    Floor::Units(Bound::new(
        1,
        "a lease is a visibility timeout, counted by SQS in whole seconds",
    )),
    Bound::new(
        12 * 60 * 60,
        "SQS holds a message invisible for twelve hours at most",
    ),
);

/// The queue binding's config: how long a delivery is leased.
#[config(namespace = "sqs__queue")]
#[derive(Clone, Debug)]
pub struct SqsQueueConfig {
    /// The visibility timeout a delivery is received under and renewed to
    /// (`LEASE_SECS`): a crashed worker's job is delivered again once it
    /// passes, and the worker renews it every third of it.
    #[config(bounds = LEASE)]
    pub lease: Duration,
}

impl Default for SqsQueueConfig {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(DEFAULT_LEASE_SECS),
        }
    }
}

impl SqsQueueConfig {
    /// A config leasing each delivery for `lease`.
    pub fn with_lease(lease: Duration) -> Self {
        Self { lease }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nest_rs_config::{Config, ConfigService, Namespaced, Result};

    fn read(vars: &[(&str, &str)], base: SqsQueueConfig) -> Result<SqsQueueConfig> {
        SqsQueueConfig::from_env(
            &ConfigService::with_vars("sqs__queue", vars.iter().copied()),
            base,
        )
    }

    #[test]
    fn the_namespace_is_the_crate_word_then_the_binding_word() {
        assert_eq!(SqsQueueConfig::NAMESPACE, "sqs__queue");
    }

    #[test]
    fn the_lease_defaults_to_30s_and_reads_the_env() {
        assert_eq!(SqsQueueConfig::default().lease, Duration::from_secs(30));
        let cfg = read(&[("LEASE_SECS", "45")], SqsQueueConfig::default()).expect("ok");
        assert_eq!(cfg.lease, Duration::from_secs(45));
    }

    #[test]
    fn a_lease_outside_its_bounds_is_refused_naming_the_variable() {
        let var = nest_rs_config::var_name("sqs__queue", "LEASE_SECS");
        for value in ["0", "43201"] {
            let refused = read(&[("LEASE_SECS", value)], SqsQueueConfig::default())
                .expect_err("refused")
                .to_string();
            assert!(refused.contains(&var), "{refused}");
        }
    }
}
