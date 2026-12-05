//! [`SqsListenerConfig`] — every listener's lease, concurrency, timeout and
//! drain window: `<PREFIX>_SQS__LISTENER__*`.

use std::time::Duration;

use nest_rs_config::{Bound, CountBounds, DurationBounds, Floor, config};

/// The default lease, in seconds: SQS's own default visibility timeout.
const DEFAULT_LEASE_SECS: u64 = 30;

/// The default number of messages one listener handles at once.
const DEFAULT_CONCURRENCY: usize = 10;

/// The default drain window, the queue port's: it fits Kubernetes' default
/// 30 s grace beside the hooks and the telemetry flush.
const DEFAULT_SHUTDOWN_TIMEOUT_SECS: u64 = 20;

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

const CONCURRENCY: CountBounds = CountBounds::new(
    Bound::new(1, "a listener handling no message at once reads nothing"),
    Bound::new(
        1024,
        "each message holds a task, a lease renewed and a database connection while it runs; \
         throughput past this is replicas",
    ),
);

const TIMEOUT: DurationBounds = DurationBounds::secs(
    Floor::AboveZero("a zero timeout cuts every handler before it starts"),
    Bound::new(
        12 * 60 * 60,
        "SQS holds a message invisible for twelve hours at most, renewals included",
    ),
);

const SHUTDOWN_TIMEOUT: DurationBounds = DurationBounds::secs(
    Floor::Units(Bound::new(
        1,
        "the drain keeps up to half its window to hand cut messages back, and with none a \
         message handled at shutdown waits out its lease",
    )),
    Bound::new(
        60 * 60,
        "a stopping replica holds its rollout for as long as it drains",
    ),
);

/// Every SQS listener's settings on one client instance.
#[config(namespace = "sqs__listener")]
#[derive(Clone, Debug)]
pub struct SqsListenerConfig {
    /// The visibility timeout a message is received under and renewed to
    /// (`LEASE_SECS`): a crashed replica's message is delivered again once it
    /// passes, and a running handler renews it every third of it.
    #[config(bounds = LEASE)]
    pub lease: Duration,
    /// How many messages each listener handles at once on one replica
    /// (`CONCURRENCY`), each listener from a pool of its own.
    #[config(bounds = CONCURRENCY)]
    pub concurrency: usize,
    /// How long a handler runs before it is cut, its writes rolled back and
    /// its message left to be delivered again (`TIMEOUT_SECS`).
    #[config(bounds = TIMEOUT)]
    pub timeout: Duration,
    /// How long a stopping listener lets running handlers finish
    /// (`SHUTDOWN_TIMEOUT_SECS`); past it, less a reserve, the rest are cut
    /// and their messages made visible again.
    #[config(bounds = SHUTDOWN_TIMEOUT)]
    pub shutdown_timeout: Duration,
}

impl Default for SqsListenerConfig {
    fn default() -> Self {
        Self {
            lease: Duration::from_secs(DEFAULT_LEASE_SECS),
            concurrency: DEFAULT_CONCURRENCY,
            timeout: nest_rs_core::JOB_TIMEOUT,
            shutdown_timeout: Duration::from_secs(DEFAULT_SHUTDOWN_TIMEOUT_SECS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nest_rs_config::{Config, ConfigService, Namespaced, Result};

    fn read(vars: &[(&str, &str)]) -> Result<SqsListenerConfig> {
        SqsListenerConfig::from_env(
            &ConfigService::with_vars("sqs__listener", vars.iter().copied()),
            SqsListenerConfig::default(),
        )
    }

    #[test]
    fn the_namespace_is_the_crate_word_then_the_binding_word() {
        assert_eq!(SqsListenerConfig::NAMESPACE, "sqs__listener");
    }

    #[test]
    fn every_field_defaults_and_reads_its_variable() {
        let defaults = SqsListenerConfig::default();
        assert_eq!(defaults.lease, Duration::from_secs(30));
        assert_eq!(defaults.concurrency, 10);
        let config = read(&[
            ("LEASE_SECS", "60"),
            ("CONCURRENCY", "4"),
            ("TIMEOUT_SECS", "90"),
            ("SHUTDOWN_TIMEOUT_SECS", "5"),
        ])
        .expect("read");
        assert_eq!(config.lease, Duration::from_secs(60));
        assert_eq!(config.concurrency, 4);
        assert_eq!(config.timeout, Duration::from_secs(90));
        assert_eq!(config.shutdown_timeout, Duration::from_secs(5));
    }

    #[test]
    fn a_value_outside_its_bounds_is_refused_naming_the_variable() {
        for (key, value) in [
            ("LEASE_SECS", "0"),
            ("CONCURRENCY", "0"),
            ("TIMEOUT_SECS", "0"),
        ] {
            let refused = read(&[(key, value)]).expect_err("refused").to_string();
            assert!(
                refused.contains(&nest_rs_config::var_name("sqs__listener", key)),
                "{refused}"
            );
        }
    }
}
