//! [`SqsListenerConfig`] — every listener's lease, concurrency, timeout and
//! drain window: `<PREFIX>_SQS__LISTENER__*`.

use std::time::Duration;

use nest_rs_config::{Bound, CountBounds, DurationBounds, Floor, config};

use super::SqsListener;
use crate::SqsError;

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

impl SqsListenerConfig {
    /// The settings the listener `L` runs on: these, each overridden by the
    /// constant `L` declares, which is held to the range its variable is.
    pub(crate) fn for_listener<L: SqsListener>(&self) -> Result<Self, SqsError> {
        let refused = |constant, why| SqsError::ListenerSetting {
            listener: nest_rs_core::__private::short_type_name::<L>(),
            constant,
            why,
        };
        let mut config = self.clone();
        if let Some(lease) = L::LEASE {
            config.lease = within(lease, LEASE).map_err(|why| refused("LEASE", why))?;
        }
        if let Some(timeout) = L::TIMEOUT {
            config.timeout = within(timeout, TIMEOUT).map_err(|why| refused("TIMEOUT", why))?;
        }
        if let Some(concurrency) = L::CONCURRENCY {
            let count = u64::try_from(concurrency).unwrap_or(u64::MAX);
            if count < CONCURRENCY.least().count {
                return Err(refused("CONCURRENCY", CONCURRENCY.least().why));
            }
            if count > CONCURRENCY.most().count {
                return Err(refused("CONCURRENCY", CONCURRENCY.most().why));
            }
            config.concurrency = concurrency;
        }
        Ok(config)
    }
}

/// `value` when `bounds` hold it — in whole units, past a floor counted in
/// them — or why not.
fn within(value: Duration, bounds: DurationBounds) -> Result<Duration, &'static str> {
    let unit = bounds.unit();
    let (least, why) = match bounds.least() {
        Floor::Units(floor) => {
            if !value.as_nanos().is_multiple_of(unit.duration(1).as_nanos()) {
                return Err(floor.why);
            }
            (unit.duration(floor.count), floor.why)
        }
        Floor::AboveZero(why) => (Duration::from_nanos(1), why),
        _ => return Err("this release does not know the floor of the range"),
    };
    if value < least {
        return Err(why);
    }
    if value > unit.duration(bounds.most().count) {
        return Err(bounds.most().why);
    }
    Ok(value)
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

    struct Overriding;

    impl SqsListener for Overriding {
        const QUEUE: &'static str = "overriding";
        const CONCURRENCY: Option<usize> = Some(2);
        const LEASE: Option<Duration> = Some(Duration::from_secs(90));
        const TIMEOUT: Option<Duration> = Some(Duration::from_millis(1500));

        async fn handle(&self, _: crate::ForeignMessage) -> anyhow::Result<()> {
            Ok(())
        }
    }

    struct Keeping;

    impl SqsListener for Keeping {
        const QUEUE: &'static str = "keeping";

        async fn handle(&self, _: crate::ForeignMessage) -> anyhow::Result<()> {
            Ok(())
        }
    }

    macro_rules! refusing {
        ($name:ident, $key:ident: $ty:ty = $value:expr) => {
            struct $name;

            impl SqsListener for $name {
                const QUEUE: &'static str = "refusing";
                const $key: Option<$ty> = Some($value);

                async fn handle(&self, _: crate::ForeignMessage) -> anyhow::Result<()> {
                    Ok(())
                }
            }
        };
    }

    refusing!(NoConcurrency, CONCURRENCY: usize = 0);
    refusing!(TooMuchConcurrency, CONCURRENCY: usize = 1025);
    refusing!(SubSecondLease, LEASE: Duration = Duration::from_millis(1500));
    refusing!(EndlessLease, LEASE: Duration = Duration::from_secs(12 * 60 * 60 + 1));
    refusing!(NoTimeout, TIMEOUT: Duration = Duration::ZERO);

    #[test]
    fn a_listener_overrides_each_setting_it_declares_and_keeps_the_rest() {
        let instance = SqsListenerConfig {
            shutdown_timeout: Duration::from_secs(7),
            ..SqsListenerConfig::default()
        };
        let overridden = instance.for_listener::<Overriding>().expect("in range");
        assert_eq!(overridden.concurrency, 2);
        assert_eq!(overridden.lease, Duration::from_secs(90));
        assert_eq!(overridden.timeout, Duration::from_millis(1500));
        assert_eq!(overridden.shutdown_timeout, Duration::from_secs(7));
        let kept = instance
            .for_listener::<Keeping>()
            .expect("nothing overridden");
        assert_eq!(kept.concurrency, instance.concurrency);
        assert_eq!(kept.lease, instance.lease);
        assert_eq!(kept.timeout, instance.timeout);
    }

    #[test]
    fn a_listener_setting_outside_its_range_is_refused_naming_the_constant() {
        let instance = SqsListenerConfig::default();
        for (refused, constant) in [
            (
                instance.for_listener::<NoConcurrency>(),
                "NoConcurrency::CONCURRENCY",
            ),
            (
                instance.for_listener::<TooMuchConcurrency>(),
                "TooMuchConcurrency::CONCURRENCY",
            ),
            (
                instance.for_listener::<SubSecondLease>(),
                "SubSecondLease::LEASE",
            ),
            (
                instance.for_listener::<EndlessLease>(),
                "EndlessLease::LEASE",
            ),
            (instance.for_listener::<NoTimeout>(), "NoTimeout::TIMEOUT"),
        ] {
            let rendered = refused.expect_err(constant).to_string();
            assert!(rendered.contains(constant), "{rendered}");
        }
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
