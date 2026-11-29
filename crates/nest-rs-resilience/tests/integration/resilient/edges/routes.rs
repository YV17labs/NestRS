//! A decorated handler and `#[sse]` route of a `#[routes]` block, failing, then
//! refused, and each attempted again within its one request.

use std::sync::Arc;
use std::time::Duration;

use http::StatusCode;
use nest_rs_core::operation_log::TARGET as OPERATIONS;
use nest_rs_core::{code, instance, module};
use nest_rs_http::futures_util::stream;
use nest_rs_http::{SseEvent, SseStream, controller, routes};
use nest_rs_reqwest::ReqwestError;
use nest_rs_resilience::{
    ResilienceError, ResilienceMiddleware, ResilienceModule, ResiliencePolicy, resilient,
};
use nest_rs_testing::{LogCapture, TestApp};

use super::{
    Attempts, PartnerFailed, UpstreamDown, opening_on_the_first_failure, retried_once,
    retrying_once, token_fetch_refused, upstream_down,
};

#[controller(path = "/decorated")]
struct DecoratedController {
    #[inject]
    upstream: Arc<ResiliencePolicy>,
    #[inject]
    attempts: Arc<Attempts>,
}

#[routes]
impl DecoratedController {
    #[get("/")]
    #[public]
    #[resilient(upstream)]
    async fn preview(&self) -> Result<String, ResilienceError<UpstreamDown>> {
        Err(upstream_down())
    }

    /// A stream whose opening calls the upstream.
    #[sse("/feed")]
    #[public]
    #[resilient(upstream)]
    async fn feed(&self) -> Result<SseStream, ResilienceError<UpstreamDown>> {
        if self.attempts.first() {
            return Err(upstream_down());
        }
        Ok(SseStream::new(stream::iter([SseEvent::message("moved")])))
    }
}

#[module(
    imports = [ResilienceModule::for_root(opening_on_the_first_failure())],
    providers = [DecoratedController, Attempts],
)]
struct DecoratedHttpModule;

#[tokio::test(start_paused = true)]
async fn a_route_answers_its_refusal_503_with_the_breakers_wait() {
    let app = TestApp::for_module::<DecoratedHttpModule>()
        .await
        .expect("a decorated route boots");

    let failed = app.http().get("/decorated").send().await;
    failed.assert_status(StatusCode::INTERNAL_SERVER_ERROR);

    let refused = app.http().get("/decorated").send().await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    refused.assert_header("retry-after", "30");
    refused
        .json()
        .await
        .value()
        .object()
        .get("code")
        .assert_string(code::UNAVAILABLE.as_str());
}

#[tokio::test(start_paused = true)]
async fn an_sse_route_answers_its_refusal_503_with_the_breakers_wait() {
    let app = TestApp::for_module::<DecoratedHttpModule>()
        .await
        .expect("a decorated stream boots");

    let failed = app.http().get("/decorated/feed").send().await;
    failed.assert_status(StatusCode::INTERNAL_SERVER_ERROR);

    let refused = app.http().get("/decorated/feed").send().await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    refused.assert_header("retry-after", "30");
    refused
        .json()
        .await
        .value()
        .object()
        .get("code")
        .assert_string(code::UNAVAILABLE.as_str());
    let attempts = app.container().get::<Attempts>().expect("provided");
    assert_eq!(
        attempts.made(),
        1,
        "sent once, and the opening the breaker refused never"
    );
}

#[controller(path = "/retried")]
struct RetriedController {
    #[inject]
    upstream: Arc<ResiliencePolicy>,
    #[inject]
    attempts: Arc<Attempts>,
}

#[routes]
impl RetriedController {
    #[get("/")]
    #[public]
    #[resilient(upstream, idempotent)]
    async fn preview(&self) -> Result<String, ResilienceError<UpstreamDown>> {
        if self.attempts.first() {
            return Err(upstream_down());
        }
        Ok("previewed".to_owned())
    }

    /// A stream whose opening calls the upstream, again after a failure.
    #[sse("/feed")]
    #[public]
    #[resilient(upstream, idempotent)]
    async fn feed(&self) -> Result<SseStream, ResilienceError<UpstreamDown>> {
        if self.attempts.first() {
            return Err(upstream_down());
        }
        Ok(SseStream::new(stream::iter([SseEvent::message("moved")])))
    }
}

#[module(
    imports = [ResilienceModule::for_root(retrying_once())],
    providers = [RetriedController, Attempts],
)]
struct RetriedHttpModule;

#[tokio::test(start_paused = true)]
async fn an_sse_route_failing_once_answers_on_its_retry() {
    let app = TestApp::for_module::<RetriedHttpModule>()
        .await
        .expect("a retried stream boots");

    let answered = app.http().get("/retried/feed").send().await;
    answered.assert_status_is_ok();
    let body = answered
        .0
        .into_body()
        .into_string()
        .await
        .expect("the stream is text");
    assert!(body.contains("data: moved"), "the stream opens: {body:?}");
    let attempts = app.container().get::<Attempts>().expect("provided");
    assert_eq!(attempts.made(), 2, "the failed attempt and its retry");
}

#[tokio::test(start_paused = true)]
async fn a_route_failing_once_answers_on_its_retry_within_its_one_request() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<RetriedHttpModule>()
        .await
        .expect("a retried route boots");

    let answered = app.http().get("/retried").send().await;
    answered.assert_status_is_ok();
    answered.assert_text("previewed").await;

    let attempts = app.container().get::<Attempts>().expect("provided");
    assert_eq!(attempts.made(), 2, "the failed attempt and its retry");
    retried_once(&logs, "RetriedController", "preview");
    let request = logs.expect_one(OPERATIONS, nest_rs_http::unit::REQUEST.name());
    assert_eq!(
        request.field("status").as_deref(),
        Some("200"),
        "{request:?}"
    );
}

#[instance]
struct Partner;

#[controller(path = "/relayed")]
struct RelayedController {
    #[inject]
    upstream: Arc<ResiliencePolicy>,
    #[inject]
    partner: Arc<ResiliencePolicy<Partner>>,
}

#[routes]
impl RelayedController {
    /// A route answering `anyhow`, whose error an edge reads by its chain
    /// alone, relaying what a decorated method answers.
    #[get("/")]
    #[public]
    async fn relayed(&self) -> anyhow::Result<String> {
        Ok(self.relay().await?)
    }
}

impl RelayedController {
    /// A call through a client of the partner's policy.
    #[resilient(upstream)]
    async fn relay(&self) -> Result<String, ResilienceError<ReqwestError>> {
        let client = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
            .with(ResilienceMiddleware::new(Arc::clone(&self.partner)))
            .build();
        let answered = client.get("https://partner.example/").send().await?;
        Ok(ReqwestError::for_status(answered)?.text().await?)
    }
}

#[module(
    imports = [
        ResilienceModule::for_root(opening_on_the_first_failure()),
        ResilienceModule<Partner>,
    ],
    providers = [RelayedController],
)]
struct RelayedHttpModule;

/// The refusal a client's own policy made, carried by a `ReqwestError` a
/// decorated method passes on, reaches a route answering `anyhow`, which reads
/// its error's chain alone: its client is answered the refusal's `503` and its
/// wait, never an opaque `500`.
#[tokio::test(start_paused = true)]
async fn a_route_reading_its_errors_chain_answers_a_clients_refusal_503_with_its_wait() {
    let app = TestApp::for_module::<RelayedHttpModule>()
        .await
        .expect("a relaying route boots");
    app.container()
        .get::<ResiliencePolicy<Partner>>()
        .expect("the partner's policy")
        .open_breaker(Duration::from_secs(30))
        .expect("a breaker");

    let refused = app.http().get("/relayed").send().await;
    refused.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    refused.assert_header("retry-after", "30");
    refused
        .json()
        .await
        .value()
        .object()
        .get("code")
        .assert_string(code::UNAVAILABLE.as_str());
}

#[controller(path = "/token-fetch")]
struct TokenFetchController {
    #[inject]
    upstream: Arc<ResiliencePolicy>,
}

#[routes]
impl TokenFetchController {
    #[get("/")]
    #[public]
    async fn fetched(&self) -> anyhow::Result<String> {
        Ok(self.call().await?)
    }
}

impl TokenFetchController {
    /// A call whose client's token middleware failed.
    #[resilient(upstream)]
    async fn call(&self) -> Result<String, ResilienceError<PartnerFailed>> {
        Err(token_fetch_refused())
    }
}

#[module(
    imports = [ResilienceModule::for_root(opening_on_the_first_failure())],
    providers = [TokenFetchController],
)]
struct TokenFetchHttpModule;

/// The `401` a token middleware's own fetch was answered is the server's
/// outbound failure: a route answering `anyhow`, which reads its error's chain
/// alone, answers it opaquely, never as its client's credentials refused.
#[tokio::test(start_paused = true)]
async fn a_route_reading_its_errors_chain_answers_a_middlewares_own_problem_opaquely() {
    let app = TestApp::for_module::<TokenFetchHttpModule>()
        .await
        .expect("a relaying route boots");

    let failed = app.http().get("/token-fetch").send().await;
    failed.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    failed
        .json()
        .await
        .value()
        .object()
        .get("code")
        .assert_string(code::INTERNAL.as_str());
}
