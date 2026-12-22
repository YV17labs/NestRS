//! Covers `src/interceptor.rs` across the transports it is meant to
//! serve — both refusals the edge decorates.
//!
//! `/graphql` is absent: it answers an unauthenticated operation `200 OK` with an
//! `UNAUTHENTICATED` frame, so there is no `401` to carry a challenge.

use crate::AlwaysUnauthorized;
use nest_rs_authn::{AuthnConfig, AuthnModule};
use nest_rs_core::{Layer, async_trait, injectable, module};
use nest_rs_guards::{BearerErrorCode, Denial, GlobalGuards, Guard, GuardFor, Scope};
use nest_rs_http::challenge::{BEARER, NoBearerChallenge};
use nest_rs_http::{StatusCode, header};
use nest_rs_http::{controller, routes};
use nest_rs_oauth_resource::{OAuthResourceConfig, OAuthResourceModule, WELL_KNOWN_PATH};
use nest_rs_testing::{LogCapture, TestApp};
use nest_rs_ws::{WsModule, gateway, messages};

use crate::{EchoTool, challenge};

const RESOURCE: &str = "http://localhost";
const SECRET: &str = "transport-parity-secret-0123456789";

/// The scope the step-up guard below demands, and the one the scoped deployment advertises.
const REQUIRED: Scope = Scope::new("posts:write");

/// What the `401` challenge must be, on every transport that can carry one.
fn expected() -> String {
    format!("Bearer resource_metadata=\"{RESOURCE}{WELL_KNOWN_PATH}\"")
}

fn authn() -> nest_rs_authn::AuthnSetup {
    AuthnModule::for_root(AuthnConfig {
        secret: Some(SECRET.into()),
        ..AuthnConfig::default()
    })
}

fn discovery() -> nest_rs_oauth_resource::OAuthResourceSetup {
    OAuthResourceModule::for_root(OAuthResourceConfig {
        resource: Some(RESOURCE.into()),
        authorization_servers: vec!["https://auth.example.com".into()],
        ..Default::default()
    })
}

fn scoped_resource_server() -> nest_rs_oauth_resource::OAuthResourceSetup {
    OAuthResourceModule::for_root(OAuthResourceConfig {
        resource: Some(RESOURCE.into()),
        authorization_servers: vec!["https://auth.example.com".into()],
        scopes_supported: vec!["posts:read".into(), REQUIRED.into()],
        ..Default::default()
    })
}

#[module(imports = [authn(), discovery()], providers = [EchoTool])]
struct McpResourceServer;

#[tokio::test]
async fn the_boot_names_the_interceptor_the_import_brings() {
    let logs = LogCapture::install();
    TestApp::for_module::<McpResourceServer>()
        .await
        .expect("boots");

    let registered = logs.expect_one(nest_rs_core::target::LAYERS, "interceptor registered");
    assert_eq!(
        registered.field("layer").as_deref(),
        Some("OAuthResourceChallengeInterceptor")
    );
}

#[tokio::test]
async fn an_mcp_endpoint_refusing_an_unauthenticated_call_carries_the_pointer() {
    // `/mcp` refuses at its own request stage; discovery still decorates the refusal.
    let app = TestApp::for_module::<McpResourceServer>()
        .await
        .expect("boots");

    let resp = app.http().post("/mcp").send().await;
    resp.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(challenge(&resp.0), expected());
}

#[gateway(path = "/ws")]
#[use_guards(AlwaysUnauthorized)]
struct ChatGateway;

#[messages]
impl ChatGateway {
    #[subscribe_message("ping")]
    async fn ping(&self) -> String {
        "pong".into()
    }
}

#[module(
    imports = [WsModule, authn(), discovery()],
    providers = [ChatGateway, AlwaysUnauthorized],
)]
struct WsResourceServer;

#[tokio::test]
async fn a_refused_websocket_upgrade_carries_the_pointer() {
    let app = TestApp::for_module::<WsResourceServer>()
        .await
        .expect("boots");

    let resp = app.http().get("/ws").send().await;
    resp.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(challenge(&resp.0), expected());
}

/// Stands in for the real chain's verdict: authenticated, but the token's scope falls short.
#[injectable]
#[derive(Default, Layer)]
struct TokenTooNarrow;

#[async_trait]
impl Guard for TokenTooNarrow {
    fn phase(&self) -> nest_rs_guards::GuardPhase {
        nest_rs_guards::GuardPhase::Authorization
    }

    async fn check_http(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Err(Denial::insufficient_scope([REQUIRED], "forbidden"))
    }

    async fn check(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<nest_rs_http::HttpView> for TokenTooNarrow {}

/// A refusal no wider token fixes, so no challenge may be emitted.
#[injectable]
#[derive(Default, Layer)]
struct NeverAllowed;

#[async_trait]
impl Guard for NeverAllowed {
    fn phase(&self) -> nest_rs_guards::GuardPhase {
        nest_rs_guards::GuardPhase::Authorization
    }

    async fn check_http(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Err(Denial::forbidden("forbidden"))
    }

    async fn check(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<nest_rs_http::HttpView> for NeverAllowed {}

/// The step-up challenge: its error code, the scope to request, and the document.
fn assert_is_step_up(challenge: &str) {
    assert!(
        challenge.contains("error=\"insufficient_scope\""),
        "RFC 6750 §3.1 — without the code a client cannot tell this from a final refusal: {challenge}",
    );
    assert!(
        challenge.contains(&format!("scope=\"{REQUIRED}\"")),
        "the client is told exactly what to ask for: {challenge}",
    );
    assert!(
        challenge.contains(&format!(
            "resource_metadata=\"{RESOURCE}{WELL_KNOWN_PATH}\""
        )),
        "and where to ask — the same document the 401 points at: {challenge}",
    );
}

#[controller(path = "/posts")]
#[use_guards(TokenTooNarrow)]
struct PostsController;

#[routes]
impl PostsController {
    #[post("/")]
    async fn create(&self) -> &'static str {
        "created"
    }
}

#[controller(path = "/admin")]
#[use_guards(NeverAllowed)]
struct AdminController;

#[routes]
impl AdminController {
    #[get("/")]
    async fn index(&self) -> &'static str {
        "admin"
    }
}

#[module(
    imports = [authn(), scoped_resource_server()],
    providers = [PostsController, TokenTooNarrow, AdminController, NeverAllowed],
)]
struct HttpResourceServer;

#[tokio::test]
async fn an_http_scope_denial_tells_the_client_which_scope_to_request() {
    let app = TestApp::for_module::<HttpResourceServer>()
        .await
        .expect("boots");

    let resp = app.http().post("/posts").send().await;
    resp.assert_status(StatusCode::FORBIDDEN);
    assert_is_step_up(&challenge(&resp.0));
}

#[tokio::test]
async fn an_ordinary_forbidden_carries_no_challenge_at_all() {
    let app = TestApp::for_module::<HttpResourceServer>()
        .await
        .expect("boots");

    let resp = app.http().get("/admin").send().await;
    resp.assert_status(StatusCode::FORBIDDEN);
    assert!(
        resp.0.headers().get(header::WWW_AUTHENTICATE).is_none(),
        "a final refusal must not advertise a recovery that does not exist",
    );
}

#[module(
    imports = [authn(), scoped_resource_server()],
    providers = [EchoTool, TokenTooNarrow],
)]
struct McpStepUpServer;

#[module(imports = [McpStepUpServer], providers = [GlobalGuards<(TokenTooNarrow,)>])]
struct AnMcpScopeDenialCarriesTheSameChallengeApp;

#[tokio::test]
async fn an_mcp_scope_denial_carries_the_same_challenge() {
    // `/mcp` is a self-mount: the transport's request stage runs the global pool.
    let app = TestApp::builder()
        .module::<AnMcpScopeDenialCarriesTheSameChallengeApp>()
        .build()
        .await
        .expect("boots");

    let resp = app.http().post("/mcp").send().await;
    resp.assert_status(StatusCode::FORBIDDEN);
    assert_is_step_up(&challenge(&resp.0));
}

/// A deployment advertising `posts:read` alone while the guard demands `posts:write`.
fn drifted_resource_server() -> nest_rs_oauth_resource::OAuthResourceSetup {
    OAuthResourceModule::for_root(OAuthResourceConfig {
        resource: Some(RESOURCE.into()),
        authorization_servers: vec!["https://auth.example.com".into()],
        scopes_supported: vec!["posts:read".into()],
        ..Default::default()
    })
}

#[module(
    imports = [authn(), drifted_resource_server()],
    providers = [PostsController, TokenTooNarrow],
)]
struct DriftedResourceServer;

#[tokio::test]
async fn a_scope_the_document_never_advertises_is_reported_at_warn() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<DriftedResourceServer>()
        .await
        .expect("boots");

    let resp = app.http().post("/posts").send().await;
    resp.assert_status(StatusCode::FORBIDDEN);
    assert_is_step_up(&challenge(&resp.0));

    let event = logs.expect_one(
        nest_rs_oauth_resource::TARGET,
        "denied for a scope this resource does not advertise — a client following \
         the metadata document cannot request it",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(
        event.field("reason").as_deref(),
        Some("scope_not_advertised")
    );
    assert_eq!(
        event.field("scopes").as_deref(),
        Some(REQUIRED.as_str()),
        "the event names the scope that is missing from the document, got {:?}",
        event.fields,
    );
}

/// A guard that refuses the way a real authentication guard does, so the response
/// carries the RFC 6750 §3.1 `error` code this layer cannot reconstruct.
#[injectable]
#[derive(Layer)]
struct ExpiredCredential;

#[async_trait]
impl Guard for ExpiredCredential {
    fn phase(&self) -> nest_rs_guards::GuardPhase {
        nest_rs_guards::GuardPhase::Authorization
    }

    async fn check_http(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        // What `AuthnGuard` returns for an expired token.
        Err(Denial::invalid_credential(
            "invalid token",
            BearerErrorCode::INVALID_TOKEN,
        ))
    }

    async fn check(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<nest_rs_http::HttpView> for ExpiredCredential {}

#[controller(path = "/guarded")]
#[use_guards(ExpiredCredential)]
struct GuardedController;

#[routes]
impl GuardedController {
    #[get("/")]
    #[public]
    async fn index(&self) -> &'static str {
        "unreachable"
    }
}

#[module(
    imports = [authn(), discovery()],
    providers = [GuardedController, ExpiredCredential],
)]
struct ChallengeApp;

/// A handler's own challenge carries the RFC 6750 §3.1 `error` code, so the
/// discovery pointer is spliced in beside it rather than over it.
#[tokio::test]
async fn a_challenge_carrying_an_error_code_keeps_it_and_gains_the_pointer() {
    let app = TestApp::for_module::<ChallengeApp>().await.expect("boots");

    let response = app
        .http()
        .get("/guarded")
        .header("authorization", "Bearer expired-token")
        .send()
        .await;
    response.assert_status(nest_rs_http::StatusCode::UNAUTHORIZED);

    let challenge = crate::challenge(&response.0);

    assert!(
        challenge.contains(r#"error="invalid_token""#),
        "the handler's reason survives: {challenge}",
    );
    assert!(
        challenge.contains("resource_metadata="),
        "and the deployment's pointer is merged in: {challenge}",
    );
}

/// A login refusing a password through `?` on `CredentialError`, whose `401`
/// says *these credentials are wrong*, and a bare `401` beside it.
#[controller(path = "/session")]
struct SessionController;

#[routes]
impl SessionController {
    #[post("/")]
    #[public]
    async fn login(&self) -> nest_rs_http::Result<&'static str> {
        Err(nest_rs_authn::CredentialError.into())
    }

    #[get("/expired")]
    #[public]
    async fn expired(&self) -> nest_rs_http::Result<&'static str> {
        Err(nest_rs_http::HttpError::from_status(
            StatusCode::UNAUTHORIZED,
        ))
    }
}

#[module(imports = [authn(), discovery()], providers = [SessionController])]
struct SessionServer;

/// The marker a handler's `Err` carries out of its rendering reaches the unit
/// stage and the client's response, so a wrong password is answered the bare
/// challenge every `401` owes and never the resource's pointer, while a bare
/// `401` still gains it.
#[tokio::test]
async fn no_bearer_challenge_survives_rendering() {
    let app = TestApp::for_module::<SessionServer>().await.expect("boots");

    let refused = app.http().post("/session").send().await;
    refused.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(
        challenge(&refused.0),
        BEARER,
        "a wrong password points at no authorization server",
    );
    assert!(
        refused.0.extensions().get::<NoBearerChallenge>().is_some(),
        "the mark the handler's error set reaches the response the client is sent",
    );

    let bare = app.http().get("/session/expired").send().await;
    bare.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(challenge(&bare.0), expected());
}
