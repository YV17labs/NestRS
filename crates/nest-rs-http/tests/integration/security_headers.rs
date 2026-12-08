//! Security headers on the wire, through `HttpConfig.security_headers` built in
//! code, which no environment read validated: an invalid value must not make a
//! header quietly disappear, and a value a route set is its own.

use std::time::Duration;

use http::StatusCode;
use nest_rs_core::{Module, module};
use nest_rs_http::{HttpConfig, HttpSecurityHeaders, Path, controller, routes};
use nest_rs_testing::TestClient;

#[controller(path = "/pages")]
struct PagesController;

#[routes]
impl PagesController {
    #[get("/")]
    #[public]
    async fn index(&self) -> &'static str {
        "a page worth framing"
    }

    /// An image other origins embed: it states its own resource policy.
    #[get("/badge")]
    #[public]
    #[response_header("cross-origin-resource-policy", "cross-origin")]
    async fn badge(&self) -> &'static str {
        "an embeddable badge"
    }

    /// A page meant to be cached states it.
    #[get("/catalogue")]
    #[public]
    #[response_header("cache-control", "public, max-age=60")]
    async fn catalogue(&self) -> &'static str {
        "a catalogue worth caching"
    }

    #[get("/by/{slug}")]
    #[public]
    async fn by_slug(&self, Path(slug): Path<String>) -> String {
        slug
    }

    #[get("/slow")]
    #[public]
    async fn slow(&self) -> &'static str {
        tokio::time::sleep(Duration::from_secs(60)).await;
        "too late"
    }

    #[get("/broken")]
    #[public]
    async fn broken(&self) -> &'static str {
        panic!("a page that unwinds")
    }
}

#[module(providers = [PagesController])]
struct PagesModule;

/// [`crate::boot`], with a `HttpSecurityHeaders` pinned in code rather than
/// resolved from the environment.
async fn boot_with<M>(headers: HttpSecurityHeaders) -> TestClient
where
    M: Module + 'static,
{
    crate::boot_on::<M>(HttpConfig {
        security_headers: headers,
        ..HttpConfig::default()
    })
    .await
}

#[tokio::test]
async fn the_default_headers_are_stamped_on_every_response() {
    // The baseline: without it, a run emitting no header would pass below.
    let client = boot_with::<PagesModule>(HttpSecurityHeaders::default()).await;
    let resp = client.get("/pages").send().await;
    resp.assert_status_is_ok();
    resp.assert_header("x-frame-options", "DENY");
    resp.assert_header("x-content-type-options", "nosniff");
}

#[tokio::test]
async fn a_header_value_that_cannot_be_built_is_reported_rather_than_dropped() {
    let logs = nest_rs_testing::LogCapture::install();
    let client = boot_with::<PagesModule>(HttpSecurityHeaders {
        // A newline: legal in a `String`, refused by `HeaderValue::from_str`.
        frame_options: Some("DENY\nX-Injected: yes".to_owned()),
        ..HttpSecurityHeaders::default()
    })
    .await;

    let resp = client.get("/pages").send().await;
    resp.assert_status_is_ok();
    assert!(
        resp.0.headers().get("x-frame-options").is_none(),
        "a value that cannot be built is not sent — the alternative is \
         smuggling a second header into the response",
    );
    resp.assert_header("x-content-type-options", "nosniff");

    let event = logs.expect_one(
        "nest_rs::http",
        "failed to construct a security header despite boot validation",
    );
    assert_eq!(event.level, "error");
    assert_eq!(
        event.field("header").as_deref(),
        Some("x-frame-options"),
        "the event names which header went missing — the response cannot, \
         since its whole symptom is an absence: {:?}",
        event.fields,
    );
}

#[tokio::test]
async fn a_response_without_the_header_gets_the_default() {
    let client = boot_with::<PagesModule>(HttpSecurityHeaders::default()).await;
    let resp = client.get("/pages").send().await;
    resp.assert_status_is_ok();
    resp.assert_header("cross-origin-resource-policy", "same-origin");
}

/// The deployment's `same-origin` is the default; a route that is meant to be
/// embedded says so, and its value is the one sent, alone.
#[tokio::test]
async fn a_route_that_sets_corp_keeps_its_value() {
    let client = boot_with::<PagesModule>(HttpSecurityHeaders::default()).await;
    let resp = client.get("/pages/badge").send().await;
    resp.assert_status_is_ok();
    resp.assert_header_all("cross-origin-resource-policy", ["cross-origin"]);
    resp.assert_header("x-frame-options", "DENY");
}

#[tokio::test]
async fn a_response_stating_no_cache_control_is_sent_no_store() {
    let client = boot_with::<PagesModule>(HttpSecurityHeaders::default()).await;
    let resp = client.get("/pages").send().await;
    resp.assert_status_is_ok();
    resp.assert_header_all("cache-control", ["no-store"]);
}

#[tokio::test]
async fn a_route_that_states_its_cache_control_keeps_it() {
    let client = boot_with::<PagesModule>(HttpSecurityHeaders::default()).await;
    let resp = client.get("/pages/catalogue").send().await;
    resp.assert_status_is_ok();
    resp.assert_header_all("cache-control", ["public, max-age=60"]);
}

#[tokio::test]
async fn dropping_cache_control_sends_none_and_keeps_the_other_defaults() {
    let client = boot_with::<PagesModule>(HttpSecurityHeaders {
        cache_control: None,
        ..HttpSecurityHeaders::default()
    })
    .await;
    let resp = client.get("/pages").send().await;
    resp.assert_status_is_ok();
    resp.assert_header_is_not_exist("cache-control");
    resp.assert_header("x-content-type-options", "nosniff");
}

/// Issue #42's four reproductions and the router's own two: each answer the
/// edge writes before a guard, an interceptor or a handler can touch it.
#[tokio::test(start_paused = true)]
async fn the_answers_the_edge_writes_before_any_layer_carry_no_store() {
    let client = crate::boot_on::<PagesModule>(HttpConfig {
        max_body_bytes: 16,
        request_timeout: Some(Duration::from_secs(1)),
        ..HttpConfig::default()
    })
    .await;
    let edge_answer = |resp: &nest_rs_testing::TestResponse, status: StatusCode| {
        resp.assert_status(status);
        resp.assert_content_type("application/problem+json");
        resp.assert_header_all("cache-control", ["no-store"]);
    };

    let too_large = client
        .post("/pages")
        .header("content-length", "64")
        .body(vec![0u8; 64])
        .send()
        .await;
    edge_answer(&too_large, StatusCode::PAYLOAD_TOO_LARGE);

    let not_utf_8 = client.get("/pages/by/%FF").send().await;
    edge_answer(&not_utf_8, StatusCode::BAD_REQUEST);

    let late = client.get("/pages/slow").send().await;
    edge_answer(&late, StatusCode::SERVICE_UNAVAILABLE);
    late.assert_header("retry-after", "1");

    let unwound = client.get("/pages/broken").send().await;
    edge_answer(&unwound, StatusCode::INTERNAL_SERVER_ERROR);

    let nowhere = client.get("/nowhere").send().await;
    edge_answer(&nowhere, StatusCode::NOT_FOUND);

    let unrouted = client.delete("/pages").send().await;
    edge_answer(&unrouted, StatusCode::METHOD_NOT_ALLOWED);
    assert!(unrouted.0.headers().contains_key("allow"));
}
