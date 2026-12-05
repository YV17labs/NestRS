//! `nest-rs-sqs`'s suite against a server speaking SQS's API — moto's
//! (`moto_server -p 9324`) or ElasticMQ — at `<PREFIX>_SQS__ENDPOINT`, or
//! `http://127.0.0.1:9324`. Every queue it reads it creates, beside its
//! dead-letter queue, and purges before each case; a listener's case creates
//! its queue afresh.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod health;
mod listener;
mod queue;

use std::time::Duration;

use nest_rs_config::Surface;
use nest_rs_sqs::SqsConfig;

/// Where the suite's SQS listens.
fn endpoint() -> String {
    nest_rs_config::ConfigService::for_namespace("sqs")
        .get("ENDPOINT")
        .expect("the endpoint's variable reads")
        .unwrap_or_else(|| "http://127.0.0.1:9324".into())
}

/// The client config the suite's apps open, each call waiting `budget`.
fn sqs_config(budget: Duration) -> SqsConfig {
    SqsConfig {
        region: Some("us-east-1".into()),
        endpoint: Some(endpoint()),
        allow_http: Surface::Open,
        access_key_id: "test".to_owned().into(),
        secret_access_key: "test".to_owned().into(),
        operation_timeout: budget,
        ..SqsConfig::default()
    }
}

/// The SDK's client to the suite's SQS, for what a case does beside the app.
fn sdk() -> aws_sdk_sqs::Client {
    let config = aws_sdk_sqs::Config::builder()
        .behavior_version(aws_sdk_sqs::config::BehaviorVersion::latest())
        .region(aws_sdk_sqs::config::Region::new("us-east-1"))
        .endpoint_url(endpoint())
        .credentials_provider(aws_sdk_sqs::config::Credentials::new(
            "test", "test", None, None, "e2e",
        ))
        .http_client(aws_smithy_http_client::Builder::new().build_http())
        .build();
    aws_sdk_sqs::Client::from_conf(config)
}
