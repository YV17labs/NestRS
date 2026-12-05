//! [`SqsConfig`] — where the client reaches SQS, as whom, and how long it
//! waits: `<PREFIX>_SQS__*`, or `<PREFIX>_SQS__<INSTANCE>__*` for a named
//! instance.

use std::time::Duration;

use nest_rs_config::{
    Bound, ClientTls, ConfigError, ConfigService, DurationBounds, Floor, Surface, config,
    endpoint_shown,
};
use nest_rs_core::Secret;

/// The default per-call budget, in seconds: well under the queue port's net,
/// and a third of the default lease with room for the renewal it bounds.
const DEFAULT_OPERATION_TIMEOUT_SECS: u64 = 10;

/// The default connect budget, in seconds.
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 5;

const OPERATION_TIMEOUT: DurationBounds = DurationBounds::secs(
    Floor::AboveZero("a zero budget gives up on every call before SQS is asked"),
    Bound::new(
        60 * 60,
        "the budget bounds every call a caller waits on, and an SQS silent for an hour is \
         gone rather than slow",
    ),
);

const CONNECT_TIMEOUT: DurationBounds = DurationBounds::secs(
    Floor::AboveZero("a zero budget gives up on every connection before it opens"),
    Bound::new(
        60 * 60,
        "a connection that has not opened in an hour never will",
    ),
);

/// The longest name SQS gives a queue, a FIFO queue's `.fifo` included.
pub(crate) const QUEUE_NAME_MOST: usize = 80;

/// What a queue's dead-letter queue appends to its name.
pub(crate) const DEAD_LETTER_SUFFIX: &str = "-dlq";

/// The longest prefix that still leaves a one-character queue its
/// dead-letter queue within SQS's eighty characters.
const QUEUE_PREFIX_MOST: usize = QUEUE_NAME_MOST - DEAD_LETTER_SUFFIX.len() - 1;

/// Whether `name` holds only what SQS takes in a queue's name: ASCII letters,
/// digits, `-` and `_`.
pub(crate) fn queue_name_chars(name: &str) -> bool {
    name.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// What the plaintext endpoint risks, as the refusal and the warning say it.
pub(crate) const PLAINTEXT: &str = "the endpoint is reached over plain HTTP: the request \
     signatures and every job's payload travel unencrypted";

/// The SQS client of one instance: `<PREFIX>_SQS__*` for the default one.
///
/// Every field is optional in a deployment on AWS: the region and the
/// credentials then come from the SDK's default chain — the environment's
/// `AWS_*`, the shared profile, a web identity, the ECS or EC2 role. The
/// `endpoint` points the client at a server speaking SQS's API (ElasticMQ,
/// LocalStack) instead of AWS's regional one; one over plain `http://` is
/// refused unless `allow_http` is open, which it is under a development or
/// test profile alone.
///
/// ```
/// use std::time::Duration;
///
/// use nest_rs_sqs::SqsConfig;
///
/// let config = SqsConfig {
///     region: Some("eu-west-1".into()),
///     operation_timeout: Duration::from_secs(5),
///     ..SqsConfig::default()
/// };
/// assert!(format!("{config:?}").contains("<redacted>"));
/// ```
#[config(namespace = "sqs")]
#[derive(Clone, Debug)]
pub struct SqsConfig {
    /// The AWS region (`REGION`); unset, the SDK's default chain decides.
    pub region: Option<String>,
    /// The endpoint the client calls (`ENDPOINT`) in place of the region's own.
    pub endpoint: Option<String>,
    /// Whether an `http://` endpoint is accepted (`ALLOW_HTTP`).
    pub allow_http: Surface,
    /// A static access key id (`ACCESS_KEY_ID`), set with its secret or not at all.
    pub access_key_id: Secret<String>,
    /// The static key's secret (`SECRET_ACCESS_KEY`).
    pub secret_access_key: Secret<String>,
    /// The session token of temporary static credentials (`SESSION_TOKEN`).
    pub session_token: Option<Secret<String>>,
    /// The longest one call waits for its answer, retries included
    /// (`OPERATION_TIMEOUT_SECS`).
    #[config(bounds = OPERATION_TIMEOUT)]
    pub operation_timeout: Duration,
    /// The longest a connection takes to open (`CONNECT_TIMEOUT_SECS`).
    #[config(bounds = CONNECT_TIMEOUT)]
    pub connect_timeout: Duration,
    /// What the endpoint's certificate must chain to (`TLS_CA_CERT`).
    pub tls: ClientTls,
    /// Prepended to every queue name this client reaches (`QUEUE_PREFIX`), so
    /// two deployments sharing an account and region — `staging-`, `prod-` —
    /// keep apart queues their code names alike. Empty by default.
    pub queue_prefix: String,
}

impl Default for SqsConfig {
    fn default() -> Self {
        Self {
            region: None,
            endpoint: None,
            allow_http: Surface::ByProfile,
            access_key_id: Secret::default(),
            secret_access_key: Secret::default(),
            session_token: None,
            operation_timeout: Duration::from_secs(DEFAULT_OPERATION_TIMEOUT_SECS),
            connect_timeout: Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS),
            tls: ClientTls::default(),
            queue_prefix: String::new(),
        }
    }
}

/// The credentials a config names.
pub(crate) enum StaticCredentials<'a> {
    /// None: the SDK's default chain resolves them.
    Chain,
    /// A static pair, and its session token if any.
    Pair {
        id: &'a str,
        secret: &'a str,
        token: Option<&'a str>,
    },
}

impl SqsConfig {
    /// Refuse what the client cannot honour, naming `namespace`'s variables:
    /// half a static pair, an endpoint that is no URL, plain HTTP where it is
    /// closed, TLS material beside it, a client certificate (the SDK's client
    /// presents none), and bounds a value pinned in code breaks.
    pub(crate) fn check(&self, namespace: &str) -> Result<StaticCredentials<'_>, ConfigError> {
        let env = ConfigService::for_namespace(namespace);
        Self::OPERATION_TIMEOUT.check(namespace, self.operation_timeout)?;
        Self::CONNECT_TIMEOUT.check(namespace, self.connect_timeout)?;
        self.tls.check(&env)?;
        self.tls.refuse_identity(&env, "the SQS client")?;
        if !queue_name_chars(&self.queue_prefix) {
            return Err(ConfigError::parse(
                env.var_name(Self::QUEUE_PREFIX.key()),
                "holds a character SQS refuses in a queue's name: use ASCII letters, digits, \
                 `-` and `_`",
            ));
        }
        if self.queue_prefix.len() > QUEUE_PREFIX_MOST {
            return Err(ConfigError::parse(
                env.var_name(Self::QUEUE_PREFIX.key()),
                format!(
                    "is longer than {QUEUE_PREFIX_MOST} characters: SQS names a queue in \
                     {QUEUE_NAME_MOST} at most, its dead-letter queue's `{DEAD_LETTER_SUFFIX}` \
                     included"
                ),
            ));
        }
        if let Some(region) = &self.region
            && region.trim().is_empty()
        {
            return Err(ConfigError::parse(
                env.var_name(Self::REGION.key()),
                "is blank: name a region, or unset it to let the AWS default chain decide",
            ));
        }
        if let Some(endpoint) = &self.endpoint {
            let endpoint_var = env.var_name(Self::ENDPOINT.key());
            match endpoint.split_once("://") {
                Some(("https", rest)) if !rest.is_empty() => {}
                Some(("http", rest)) if !rest.is_empty() => {
                    self.tls.refuse_beside_plaintext(&env, &endpoint_var)?;
                    if !self.allow_http.is_open() {
                        return Err(ConfigError::parse(
                            endpoint_var,
                            format!(
                                "names `{}`, and {PLAINTEXT}: use https://, or open {} in a \
                                 deployment that accepts it",
                                endpoint_shown(endpoint),
                                env.var_name(Self::ALLOW_HTTP.key()),
                            ),
                        ));
                    }
                }
                _ => {
                    return Err(ConfigError::parse(
                        endpoint_var,
                        "is not an http:// or https:// URL",
                    ));
                }
            }
        }
        let id = self.access_key_id.expose_secret().trim();
        let secret = self.secret_access_key.expose_secret().trim();
        let token = self
            .session_token
            .as_ref()
            .map(|token| token.expose_secret().trim())
            .filter(|token| !token.is_empty());
        match (id.is_empty(), secret.is_empty()) {
            (true, true) if token.is_none() => Ok(StaticCredentials::Chain),
            (false, false) => Ok(StaticCredentials::Pair { id, secret, token }),
            _ => Err(ConfigError::unset(
                namespace,
                if id.is_empty() {
                    Self::ACCESS_KEY_ID.key()
                } else {
                    Self::SECRET_ACCESS_KEY.key()
                },
                format!(
                    "static credentials are a pair — {} and {} — set together, a session \
                     token only beside them, or none of them to use the AWS default chain",
                    env.var_name(Self::ACCESS_KEY_ID.key()),
                    env.var_name(Self::SECRET_ACCESS_KEY.key()),
                ),
            )),
        }
    }

    /// Whether the endpoint is plain HTTP.
    pub(crate) fn plaintext(&self) -> bool {
        self.endpoint
            .as_deref()
            .is_some_and(|endpoint| endpoint.starts_with("http://"))
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_config::{Config, Namespaced};

    use super::*;

    fn read(vars: &[(&str, &str)]) -> nest_rs_config::Result<SqsConfig> {
        SqsConfig::from_env(
            &ConfigService::with_vars("sqs", vars.iter().copied()),
            SqsConfig::default(),
        )
    }

    #[test]
    fn the_namespace_is_the_crate_word() {
        assert_eq!(SqsConfig::NAMESPACE, "sqs");
    }

    #[test]
    fn every_field_reads_its_variable() {
        let config = read(&[
            ("REGION", "eu-west-3"),
            ("ENDPOINT", "https://sqs.example.test"),
            ("ACCESS_KEY_ID", "AKIDEXAMPLE"),
            ("SECRET_ACCESS_KEY", "s3cret"),
            ("OPERATION_TIMEOUT_SECS", "4"),
            ("CONNECT_TIMEOUT_SECS", "2"),
        ])
        .expect("read");
        assert_eq!(config.region.as_deref(), Some("eu-west-3"));
        assert_eq!(config.endpoint.as_deref(), Some("https://sqs.example.test"));
        assert_eq!(config.operation_timeout, Duration::from_secs(4));
        assert_eq!(config.connect_timeout, Duration::from_secs(2));
        assert!(matches!(
            config.check("sqs"),
            Ok(StaticCredentials::Pair {
                id: "AKIDEXAMPLE",
                token: None,
                ..
            })
        ));
    }

    #[test]
    fn debug_never_prints_a_credential() {
        let config = SqsConfig {
            access_key_id: "AKIDEXAMPLE".to_owned().into(),
            secret_access_key: "s3cret".to_owned().into(),
            ..SqsConfig::default()
        };
        let printed = format!("{config:?}");
        assert!(
            !printed.contains("s3cret") && !printed.contains("AKIDEXAMPLE"),
            "{printed}"
        );
    }

    #[test]
    fn no_credentials_use_the_default_chain_and_half_a_pair_is_refused() {
        assert!(matches!(
            SqsConfig::default().check("sqs"),
            Ok(StaticCredentials::Chain)
        ));
        let half = SqsConfig {
            access_key_id: "AKIDEXAMPLE".to_owned().into(),
            ..SqsConfig::default()
        };
        let Err(refused) = half.check("sqs") else {
            panic!("half a pair must be refused");
        };
        let refused = refused.to_string();
        assert!(
            refused.contains(&nest_rs_config::var_name("sqs", "SECRET_ACCESS_KEY")),
            "{refused}"
        );
        assert!(!refused.contains("AKIDEXAMPLE"), "{refused}");
    }

    #[test]
    fn an_endpoint_must_be_a_url_and_plain_http_must_be_opened() {
        let not_url = SqsConfig {
            endpoint: Some("sqs.example.test".into()),
            ..SqsConfig::default()
        };
        assert!(not_url.check("sqs").is_err());
        let closed = SqsConfig {
            endpoint: Some("http://localhost:9324".into()),
            allow_http: Surface::Closed,
            ..SqsConfig::default()
        };
        let refused = closed.check("sqs").err().expect("refused").to_string();
        assert!(
            refused.contains(&nest_rs_config::var_name("sqs", "ALLOW_HTTP")),
            "{refused}"
        );
        let open = SqsConfig {
            allow_http: Surface::Open,
            ..closed
        };
        assert!(open.check("sqs").is_ok());
        assert!(open.plaintext());
    }

    #[test]
    fn a_queue_prefix_reads_its_variable_and_is_held_to_sqs_s_names() {
        let config = read(&[("QUEUE_PREFIX", "staging-")]).expect("read");
        assert_eq!(config.queue_prefix, "staging-");
        assert!(config.check("sqs").is_ok());
        assert!(SqsConfig::default().queue_prefix.is_empty());
        let var = nest_rs_config::var_name("sqs", "QUEUE_PREFIX");
        for refused in ["stag ing", "prod.", "prod/", &"p".repeat(76)] {
            let config = SqsConfig {
                queue_prefix: refused.to_owned(),
                ..SqsConfig::default()
            };
            let rendered = config.check("sqs").err().expect(refused).to_string();
            assert!(rendered.contains(&var), "{rendered}");
        }
        let longest = SqsConfig {
            queue_prefix: "p".repeat(75),
            ..SqsConfig::default()
        };
        assert!(longest.check("sqs").is_ok());
    }

    #[test]
    fn a_timeout_outside_its_bounds_is_refused_naming_the_variable() {
        let refused = read(&[("OPERATION_TIMEOUT_SECS", "0")])
            .expect_err("refused")
            .to_string();
        assert!(
            refused.contains(&nest_rs_config::var_name("sqs", "OPERATION_TIMEOUT_SECS")),
            "{refused}"
        );
    }
}
