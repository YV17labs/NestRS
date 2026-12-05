//! [`SqsClient`] — the SDK's client for one instance, opened once at boot
//! over an HTTPS client on aws-lc-rs that trusts what [`SqsConfig::tls`]
//! names, and every queue URL it resolved.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use aws_sdk_sqs::config::timeout::TimeoutConfig;
use aws_sdk_sqs::config::{BehaviorVersion, Credentials, Region};
use aws_smithy_http_client::tls::{self, TlsContext, TrustStore};
use nest_rs_config::{Namespaced, endpoint_shown, instance_namespace};
use nest_rs_core::{Instance, Unnamed};

use crate::config::{PLAINTEXT, QUEUE_NAME_MOST, StaticCredentials, queue_name_chars};
use crate::{SqsConfig, SqsError};

// The AWS SDK quotes what crosses the wire: aws-smithy-runtime 1.16 every
// request and response, bodies included, and each operation's output at
// `trace`, and an orchestrator error at `debug`; aws-sigv4 1.6 the request it
// signs, aws-runtime 1.10 a profile's values and aws-config 1.13 a credential
// process's command at `trace`. A job's payload or a listened message is such
// a body, so each library writes below its clamp only under a filter naming it.
nest_rs_core::inventory::submit! {
    nest_rs_core::__private::LibraryClamp::new(
        "aws_smithy_runtime",
        tracing::level_filters::LevelFilter::INFO,
    )
}
nest_rs_core::inventory::submit! {
    nest_rs_core::__private::LibraryClamp::new(
        "aws_sigv4",
        tracing::level_filters::LevelFilter::DEBUG,
    )
}
nest_rs_core::inventory::submit! {
    nest_rs_core::__private::LibraryClamp::new(
        "aws_runtime",
        tracing::level_filters::LevelFilter::DEBUG,
    )
}
nest_rs_core::inventory::submit! {
    nest_rs_core::__private::LibraryClamp::new(
        "aws_config",
        tracing::level_filters::LevelFilter::DEBUG,
    )
}

/// The most queue URLs a client keeps resolved: a queue past them — a name
/// read from input — is resolved at each call instead, so names cannot grow
/// the client without bound.
const URLS_KEPT: usize = 1024;

/// The SQS client of the instance `I`, opened by
/// [`SqsModule`](crate::SqsModule) and shared by every binding over it; a
/// `Clone` shares the underlying connections.
///
/// [`sdk`](Self::sdk) hands the SDK's own client to a feature calling SQS
/// directly — it carries the config's region, endpoint, credentials,
/// timeouts and trust store.
pub struct SqsClient<I = Unnamed> {
    sdk: aws_sdk_sqs::Client,
    budget: Duration,
    /// Prepended to every queue name this client asks SQS for.
    prefix: Arc<str>,
    urls: Arc<RwLock<HashMap<String, String>>>,
    instance: PhantomData<fn() -> I>,
}

impl<I> Clone for SqsClient<I> {
    fn clone(&self) -> Self {
        Self {
            sdk: self.sdk.clone(),
            budget: self.budget,
            prefix: Arc::clone(&self.prefix),
            urls: Arc::clone(&self.urls),
            instance: PhantomData,
        }
    }
}

impl<I> std::fmt::Debug for SqsClient<I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqsClient")
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

impl<I: Instance> SqsClient<I> {
    /// Open the client `config` describes, refusing what it cannot honour
    /// and a deployment no region is set for. Nothing is sent: SQS is first
    /// reached by a binding's first call.
    pub async fn open(config: &SqsConfig) -> Result<Self, SqsError> {
        let namespace = instance_namespace::<I>(SqsConfig::NAMESPACE);
        let credentials = config.check(&namespace)?;
        if config.plaintext()
            && let Some(environment) = config.allow_http.opened_in_deployment()
        {
            tracing::warn!(
                target: crate::TARGET,
                environment = environment.as_str(),
                endpoint = %config.endpoint.as_deref().map(endpoint_shown).unwrap_or_default(),
                "{PLAINTEXT}",
            );
        }
        let trust = TrustStore::empty()
            .with_native_roots(false)
            .with_pem_certificate(config.tls.authorities_pem());
        let context = TlsContext::builder()
            .with_trust_store(trust)
            .build()
            .map_err(|error| SqsError::Tls(error.to_string()))?;
        let http = aws_smithy_http_client::Builder::new()
            .tls_provider(tls::Provider::Rustls(
                tls::rustls_provider::CryptoMode::AwsLc,
            ))
            .tls_context(context)
            .build_https();
        let timeouts = TimeoutConfig::builder()
            .connect_timeout(config.connect_timeout)
            .operation_timeout(config.operation_timeout)
            .build();
        let mut loader = aws_config::defaults(BehaviorVersion::latest())
            .http_client(http)
            .timeout_config(timeouts);
        if let Some(region) = &config.region {
            loader = loader.region(Region::new(region.trim().to_owned()));
        }
        if let StaticCredentials::Pair { id, secret, token } = credentials {
            loader = loader.credentials_provider(Credentials::new(
                id,
                secret,
                token.map(str::to_owned),
                None,
                "nest-rs-sqs",
            ));
        }
        let shared = loader.load().await;
        if shared.region().is_none() {
            return Err(SqsError::NoRegion {
                var: nest_rs_config::var_name(&namespace, SqsConfig::REGION.key()),
            });
        }
        let mut sqs = aws_sdk_sqs::config::Builder::from(&shared);
        if let Some(endpoint) = &config.endpoint {
            sqs = sqs.endpoint_url(endpoint.trim());
        }
        Ok(Self {
            sdk: aws_sdk_sqs::Client::from_conf(sqs.build()),
            budget: config.operation_timeout,
            prefix: Arc::from(config.queue_prefix.as_str()),
            urls: Arc::default(),
            instance: PhantomData,
        })
    }

    /// The SDK's client, configured as the instance's config says.
    pub fn sdk(&self) -> &aws_sdk_sqs::Client {
        &self.sdk
    }

    /// The longest one call waits for its answer.
    pub fn budget(&self) -> Duration {
        self.budget
    }

    /// The client's [`Budget`](nest_rs_core::Budget), declared by
    /// [`SqsModule`](crate::SqsModule) and by each binding beside its net.
    pub(crate) fn declared_budget() -> nest_rs_core::Budget {
        nest_rs_core::Budget::of::<Self>(
            "the SQS client",
            SqsConfig::OPERATION_TIMEOUT
                .var_or_field(&instance_namespace::<I>(SqsConfig::NAMESPACE)),
            |client| Some(client.budget),
        )
    }

    /// `builder` with the client's budget and `port`'s net over it.
    #[cfg_attr(
        not(feature = "queue"),
        expect(dead_code, reason = "a binding hands the client to its port")
    )]
    pub(crate) fn netted(
        builder: nest_rs_core::ContainerBuilder,
        port: &'static str,
        net: Duration,
    ) -> nest_rs_core::ContainerBuilder {
        builder
            .provide_meta(Self::declared_budget())
            .provide_meta(nest_rs_core::Net::over::<Self>(port, net))
    }

    /// The client [`SqsModule`](crate::SqsModule) opened for the instance
    /// `I`, for `binding`, which runs after it.
    #[cfg_attr(
        not(any(feature = "queue", feature = "listener", feature = "health")),
        expect(
            dead_code,
            reason = "a binding and the indicator read the client its module opened"
        )
    )]
    pub(crate) fn of(container: &nest_rs_core::Container, binding: &str) -> anyhow::Result<Self> {
        container
            .get::<Self>()
            .map(|client| (*client).clone())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "{binding}: `{}` was not resolved",
                    nest_rs_core::__private::short_type_name::<Self>()
                )
            })
    }

    /// Create the queue named `queue` — with `attributes`, SQS's own names —
    /// and keep its URL. SQS answers the existing queue's URL when one of that
    /// name holds the same attributes, so two replicas creating it race
    /// harmlessly.
    #[cfg_attr(
        not(feature = "queue"),
        expect(dead_code, reason = "the queue binding creates what it consumes")
    )]
    pub(crate) async fn create_queue(
        &self,
        queue: &str,
        attributes: &[(aws_sdk_sqs::types::QueueAttributeName, &str)],
    ) -> Result<String, SqsError> {
        let physical = self.physical(queue)?;
        let mut create = self.sdk.create_queue().queue_name(&physical);
        for (name, value) in attributes {
            create = create.attributes(name.clone(), *value);
        }
        let created = create
            .send()
            .await
            .map_err(|error| SqsError::call("CreateQueue", &error))?;
        let url = created.queue_url.ok_or_else(|| SqsError::Call {
            call: "CreateQueue",
            reason: "the answer carries no queue URL".to_owned(),
            code: None,
        })?;
        tracing::info!(
            target: crate::TARGET,
            queue,
            sqs_queue = %physical,
            "created the SQS queue",
        );
        self.keep(queue, &url);
        Ok(url)
    }

    #[cfg_attr(
        not(any(feature = "queue", feature = "listener")),
        expect(dead_code, reason = "a binding keeps what it resolved")
    )]
    fn keep(&self, queue: &str, url: &str) {
        let mut urls = self.urls.write().unwrap_or_else(PoisonError::into_inner);
        if urls.len() < URLS_KEPT {
            urls.insert(queue.to_owned(), url.to_owned());
        }
    }

    /// The URL of the queue named `queue`, resolved once and kept.
    #[cfg_attr(
        not(any(feature = "queue", feature = "listener")),
        expect(dead_code, reason = "a binding resolves the queues it reaches")
    )]
    pub(crate) async fn queue_url(&self, queue: &str) -> Result<String, SqsError> {
        if let Some(url) = self
            .urls
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(queue)
        {
            return Ok(url.clone());
        }
        let url = self.resolve(queue).await?;
        self.keep(queue, &url);
        Ok(url)
    }

    /// The URL SQS answers for the queue named `queue` now, kept or not.
    #[cfg_attr(
        not(any(feature = "queue", feature = "listener", feature = "health")),
        expect(dead_code, reason = "a binding and the indicator resolve queues")
    )]
    pub(crate) async fn resolve(&self, queue: &str) -> Result<String, SqsError> {
        let physical = self.physical(queue)?;
        let resolved = self
            .sdk
            .get_queue_url()
            .queue_name(&physical)
            .send()
            .await
            .map_err(|error| {
                if error
                    .as_service_error()
                    .is_some_and(aws_sdk_sqs::operation::get_queue_url::GetQueueUrlError::is_queue_does_not_exist)
                    || matches!(
                        aws_sdk_sqs::error::ProvideErrorMetadata::code(&error),
                        Some("AWS.SimpleQueueService.NonExistentQueue" | "QueueDoesNotExist")
                    )
                {
                    SqsError::NoQueue {
                        queue: physical.clone(),
                    }
                } else {
                    SqsError::call("GetQueueUrl", &error)
                }
            })?;
        let url = resolved.queue_url.ok_or_else(|| SqsError::Call {
            call: "GetQueueUrl",
            reason: "the answer carries no queue URL".to_owned(),
            code: None,
        })?;
        Ok(url)
    }

    /// The name SQS knows the queue `queue` by: the client's prefix, then
    /// `queue`, refused when SQS would refuse it.
    #[cfg_attr(
        not(any(feature = "queue", feature = "listener", feature = "health")),
        expect(dead_code, reason = "a binding and the indicator resolve queues")
    )]
    pub(crate) fn physical(&self, queue: &str) -> Result<String, SqsError> {
        let physical = format!("{}{queue}", self.prefix);
        let stem = physical.strip_suffix(".fifo").unwrap_or(&physical);
        if stem.is_empty() || !queue_name_chars(stem) {
            return Err(SqsError::QueueName {
                queue: physical,
                why: "SQS takes ASCII letters, digits, `-` and `_`, and `.fifo` at the end of \
                      a FIFO queue's",
            });
        }
        if physical.len() > QUEUE_NAME_MOST {
            return Err(SqsError::QueueName {
                queue: physical,
                why: "SQS names a queue in eighty characters at most",
            });
        }
        Ok(physical)
    }

    /// The name of every queue this client resolved and kept.
    #[cfg_attr(
        not(feature = "health"),
        expect(dead_code, reason = "the indicator asks for each queue again")
    )]
    pub(crate) fn reached(&self) -> Vec<String> {
        self.urls
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::__written_under as written;

    use super::*;

    async fn prefixed(prefix: &str) -> SqsClient {
        SqsClient::open(&SqsConfig {
            region: Some("us-east-1".into()),
            queue_prefix: prefix.to_owned(),
            access_key_id: "test".to_owned().into(),
            secret_access_key: "test".to_owned().into(),
            ..SqsConfig::default()
        })
        .await
        .expect("the client opens without calling SQS")
    }

    #[tokio::test]
    async fn a_queue_is_asked_for_by_its_prefixed_name_held_to_sqs_s_names() {
        let bare = prefixed("").await;
        assert_eq!(bare.physical("audio").expect("named"), "audio");
        let staging = prefixed("staging-").await;
        assert_eq!(staging.physical("audio").expect("named"), "staging-audio");
        assert_eq!(
            staging.physical("audio-dlq").expect("named"),
            "staging-audio-dlq"
        );
        assert_eq!(
            staging.physical("audio.fifo").expect("named"),
            "staging-audio.fifo"
        );
        let at_most = "a".repeat(80 - "staging-".len());
        assert!(staging.physical(&at_most).is_ok());
        let past = format!("{at_most}a");
        let refused = staging.physical(&past).expect_err("81 characters");
        assert!(refused.to_string().contains("eighty"), "{refused}");
        for name in ["has space", "dotted.name", ""] {
            assert!(
                matches!(bare.physical(name), Err(SqsError::QueueName { .. })),
                "{name:?}"
            );
        }
    }

    /// The SDK's events quoting a body stay closed under every bare level, and
    /// open only under a filter naming their library.
    #[test]
    fn the_sdk_s_quoting_events_open_only_under_a_filter_naming_their_library() {
        for directive in ["info", "debug", "trace"] {
            assert!(
                !written!(directive, "aws_smithy_runtime::client::orchestrator", TRACE),
                "{directive}"
            );
            assert!(
                !written!(directive, "aws_smithy_runtime::client::orchestrator", DEBUG),
                "{directive}"
            );
            assert!(
                !written!(directive, "aws_sigv4::http_request::sign", TRACE),
                "{directive}"
            );
            assert!(
                !written!(directive, "aws_runtime::env_config::property", TRACE),
                "{directive}"
            );
            assert!(
                !written!(directive, "aws_config::credential_process", TRACE),
                "{directive}"
            );
        }
        assert!(written!(
            "trace",
            "aws_smithy_runtime::client::orchestrator",
            INFO
        ));
        assert!(written!("debug", "aws_sigv4::http_request::sign", DEBUG));
        assert!(written!(
            "info,aws_smithy_runtime=trace",
            "aws_smithy_runtime::client::orchestrator",
            TRACE
        ));
    }
}
