//! Covers `src/controller.rs`: the RFC 9728 discovery flow it serves,
//! walked end to end by a client that knows only one thing: the URL of a
//! protected route.
//!
//! ```text
//! GET /posts            → 401 + WWW-Authenticate: Bearer resource_metadata="…"
//! GET <resource_metadata>  → the RFC 9728 document
//! GET <authorization_servers[0]>/.well-known/oauth-authorization-server
//!                       → the AS metadata, whose `issuer` the client validates
//! ```

use crate::{AlwaysUnauthorized, boot_error};
use nest_rs_authn::{AuthnConfig, AuthnModule};
use nest_rs_config::Surface;
use nest_rs_core::module;
use nest_rs_http::{StatusCode, controller, header, routes};
use nest_rs_oauth_resource::{
    OAuthResourceConfig, OAuthResourceModule, OAuthResourceSetup, WELL_KNOWN_PATH,
};
use nest_rs_openapi::{OpenApiConfig, OpenApiModule};
use nest_rs_testing::TestApp;
use serde_json::Value;

/// This deployment's canonical URI: the loopback origin, as `TestClient` speaks paths.
const RESOURCE: &str = "http://localhost";
/// The advertised authorization server, served by the stub below; its path
/// component makes a client walk the RFC 8414 §3.1 priority order.
const ISSUER: &str = "http://localhost/stub-as";
/// 32 bytes: HS256's floor, enforced in `JwtService::new`.
const SECRET: &str = "discovery-flow-secret-0123456789";
/// The one scope this deployment advertises.
const SCOPE: &str = "posts:read";

#[controller(path = "/posts")]
#[use_guards(AlwaysUnauthorized)]
struct PostsController;

#[routes]
impl PostsController {
    #[get("/")]
    async fn list(&self) -> &'static str {
        "never reached without a token"
    }
}

/// Stands in for the authorization server's metadata endpoint, answering only the
/// third URL of the discovery order, so a client must fall through the first two.
#[controller(path = "/stub-as")]
struct StubAuthorizationServerController;

#[routes]
impl StubAuthorizationServerController {
    #[get("/.well-known/openid-configuration")]
    #[public]
    async fn metadata(&self) -> nest_rs_http::Json<Value> {
        nest_rs_http::Json(serde_json::json!({
            "issuer": ISSUER,
            "authorization_endpoint": format!("{ISSUER}/oauth/authorize"),
            "token_endpoint": format!("{ISSUER}/oauth/token"),
            "code_challenge_methods_supported": ["S256"],
        }))
    }
}

fn authn() -> AuthnConfig {
    AuthnConfig {
        secret: Some(SECRET.into()),
        ..AuthnConfig::default()
    }
}

fn resource() -> OAuthResourceConfig {
    OAuthResourceConfig {
        resource: Some(RESOURCE.into()),
        authorization_servers: vec![ISSUER.into()],
        scopes_supported: vec![SCOPE.into()],
        ..Default::default()
    }
}

#[module(
    imports = [
        AuthnModule::for_root(authn()),
        OAuthResourceModule::for_root(resource()),
    ],
    providers = [PostsController, StubAuthorizationServerController, AlwaysUnauthorized],
)]
struct DiscoveryApp;

/// Pull a quoted parameter out of a `WWW-Authenticate` value.
fn challenge_param(challenge: &str, name: &str) -> Option<String> {
    let start = challenge.find(&format!("{name}=\""))? + name.len() + 2;
    let rest = &challenge[start..];
    Some(rest[..rest.find('"')?].to_owned())
}

/// The path of an advertised absolute URL, once it is shown to live under `origin`.
fn path_of(absolute: &str, origin: &str) -> String {
    assert!(
        absolute.starts_with(origin),
        "advertised URL `{absolute}` must live under the resource origin `{origin}`",
    );
    absolute[origin.len()..].to_owned()
}

#[tokio::test]
async fn a_client_walks_from_a_401_to_the_authorization_server() {
    let app = TestApp::for_module::<DiscoveryApp>()
        .await
        .expect("the discovery app boots");

    // Hop 1 — the client knows only the protected route.
    let denied = app.http().get("/posts").send().await;
    denied.assert_status(StatusCode::UNAUTHORIZED);
    let challenge = crate::challenge(&denied.0);

    assert_eq!(challenge_param(&challenge, "scope").as_deref(), Some(SCOPE));

    // Hop 2 — follow `resource_metadata` rather than guessing the well-known path.
    let metadata_url = challenge_param(&challenge, "resource_metadata")
        .expect("the challenge must point at the metadata document");
    assert_eq!(
        metadata_url,
        format!("{RESOURCE}{WELL_KNOWN_PATH}"),
        "the advertised URL is the RFC 9728 well-known path at the resource origin",
    );

    let document = app
        .http()
        .get(path_of(&metadata_url, RESOURCE))
        .send()
        .await;
    document.assert_status_is_ok();
    let document: Value =
        serde_json::from_slice(&document.0.into_body().into_bytes().await.expect("a body"))
            .expect("the metadata document is JSON");

    assert_eq!(
        document["resource"], RESOURCE,
        "the document must name the resource the client will put in its RFC 8707 `resource` parameter",
    );
    let issuer = document["authorization_servers"][0]
        .as_str()
        .expect("RFC 9728 requires at least one authorization server")
        .to_owned();

    // Hop 3 — the issuer has a path, so the three well-known URLs are tried in the
    // order the spec fixes.
    let (origin, tenant) = issuer.split_at(
        issuer["https://".len()..]
            .find('/')
            .map(|i| i + "https://".len())
            .expect("this test's issuer carries a path"),
    );
    let candidates = [
        format!("{origin}/.well-known/oauth-authorization-server{tenant}"),
        format!("{origin}/.well-known/openid-configuration{tenant}"),
        format!("{issuer}/.well-known/openid-configuration"),
    ];
    let mut as_document = None;
    for candidate in &candidates {
        let resp = app.http().get(path_of(candidate, origin)).send().await;
        if resp.0.status() != StatusCode::OK {
            continue;
        }
        as_document = Some(
            serde_json::from_slice::<Value>(
                &resp.0.into_body().into_bytes().await.expect("a body"),
            )
            .expect("the AS metadata is JSON"),
        );
        break;
    }
    let as_document = as_document.unwrap_or_else(|| {
        panic!("no authorization server metadata answered any of {candidates:?}")
    });

    // Every client MUST reject a document naming a different issuer.
    assert_eq!(
        as_document["issuer"], issuer,
        "the AS metadata's issuer must equal the issuer used to build the URL",
    );
    assert!(
        as_document["token_endpoint"].is_string(),
        "the client needs a token endpoint to finish the flow",
    );
}

#[tokio::test]
async fn the_metadata_endpoint_is_reachable_without_a_token() {
    let app = TestApp::for_module::<DiscoveryApp>().await.expect("boots");

    app.http()
        .get(WELL_KNOWN_PATH)
        .send()
        .await
        .assert_status_is_ok();
}

#[tokio::test]
async fn a_deployment_that_cannot_name_itself_fails_boot() {
    #[module(imports = [
        AuthnModule::for_root(authn()),
        OAuthResourceModule::for_root(OAuthResourceConfig::default()),
    ])]
    struct Incomplete;

    let err = boot_error::<Incomplete>("an unnamed resource must not boot").await;
    assert!(
        err.contains(&nest_rs_config::var_name(
            <OAuthResourceConfig as nest_rs_config::Namespaced>::NAMESPACE,
            "RESOURCE",
        )),
        "the boot failure must name the variable: {err}",
    );
}

/// RFC 9728 §1.2: a resource identifier uses the https scheme.
#[tokio::test]
async fn a_non_https_resource_identifier_is_refused() {
    #[module(imports = [
        AuthnModule::for_root(authn()),
        OAuthResourceModule::for_root(OAuthResourceConfig {
            resource: Some("http://api.example.com".into()),
            authorization_servers: vec!["https://auth.example.com".into()],
            ..OAuthResourceConfig::default()
        }),
    ])]
    struct PlainHttp;

    let err = boot_error::<PlainHttp>("http is not a canonical resource URI").await;
    assert!(
        err.contains("RFC 9728 §1.2"),
        "the refusal names the clause: {err}",
    );
}

/// Loopback is spared, for local development.
#[tokio::test]
async fn http_on_loopback_is_accepted_for_local_development() {
    #[module(imports = [
        AuthnModule::for_root(authn()),
        OAuthResourceModule::for_root(OAuthResourceConfig {
            resource: Some("http://localhost:3003".into()),
            authorization_servers: vec!["https://auth.example.com".into()],
            ..OAuthResourceConfig::default()
        }),
    ])]
    struct Loopback;

    TestApp::for_module::<Loopback>()
        .await
        .expect("localhost boots");
}

/// RFC 9728 §2's other defined methods are refused: the framework reads a bearer
/// token only from the `Authorization` header.
#[tokio::test]
async fn a_bearer_method_the_framework_does_not_honour_is_refused() {
    #[module(imports = [
        AuthnModule::for_root(authn()),
        OAuthResourceModule::for_root(OAuthResourceConfig {
            resource: Some("https://api.example.com".into()),
            authorization_servers: vec!["https://auth.example.com".into()],
            bearer_methods_supported: vec!["body".into()],
            ..OAuthResourceConfig::default()
        }),
    ])]
    struct AdvertisesBody;

    let err = boot_error::<AdvertisesBody>("body is not honoured").await;
    assert!(err.contains("Authorization"), "got: {err}");

    #[module(imports = [
        AuthnModule::for_root(authn()),
        OAuthResourceModule::for_root(OAuthResourceConfig {
            resource: Some("https://api.example.com".into()),
            authorization_servers: vec!["https://auth.example.com".into()],
            bearer_methods_supported: vec!["telepathy".into()],
            ..OAuthResourceConfig::default()
        }),
    ])]
    struct AdvertisesNonsense;

    let err = boot_error::<AdvertisesNonsense>("telepathy is not a defined method").await;
    assert!(err.contains("RFC 9728 §2"), "got: {err}");
}

/// [`resource`]'s module, at `uri`.
fn resource_at(uri: &str) -> OAuthResourceSetup {
    OAuthResourceModule::for_root(OAuthResourceConfig {
        resource: Some(uri.into()),
        ..resource()
    })
}

/// RFC 9728 §3.1: a client follows the URL the challenge holds, whatever the
/// resource's path escapes, its query or the slash before it.
#[tokio::test]
async fn a_resource_serves_its_document_at_the_url_its_challenge_advertises() {
    #[module(
        imports = [
            AuthnModule::for_root(authn()),
            resource_at("http://localhost/mcp?tenant=a"),
        ],
        providers = [PostsController, AlwaysUnauthorized],
    )]
    struct Queried;

    #[module(
        imports = [
            AuthnModule::for_root(authn()),
            resource_at("http://localhost/caf%C3%A9"),
        ],
        providers = [PostsController, AlwaysUnauthorized],
    )]
    struct Escaped;

    #[module(
        imports = [
            AuthnModule::for_root(authn()),
            resource_at("http://localhost/mcp/?tenant=a"),
        ],
        providers = [PostsController, AlwaysUnauthorized],
    )]
    struct QueriedPastASlash;

    for (booted, resource) in [
        (
            TestApp::for_module::<Queried>().await,
            "http://localhost/mcp?tenant=a",
        ),
        (
            TestApp::for_module::<Escaped>().await,
            "http://localhost/caf%C3%A9",
        ),
        (
            TestApp::for_module::<QueriedPastASlash>().await,
            "http://localhost/mcp/?tenant=a",
        ),
    ] {
        let app = booted.expect("boots");
        let denied = app.http().get("/posts").send().await;
        let advertised = challenge_param(&crate::challenge(&denied.0), "resource_metadata")
            .expect("the challenge points at the document");

        let served = app.http().get(path_of(&advertised, RESOURCE)).send().await;
        served.assert_status_is_ok();
        assert_eq!(json_of(served).await["resource"], resource);

        let another = app
            .http()
            .get(format!("{WELL_KNOWN_PATH}/another"))
            .send()
            .await;
        another.assert_status(StatusCode::NOT_FOUND);
    }
}

#[module(
    imports = [
        AuthnModule::for_root(authn()),
        OAuthResourceModule::for_root(resource()),
        OpenApiModule::for_root(OpenApiConfig {
            enabled: Surface::Open,
            ..OpenApiConfig::default()
        }),
    ],
)]
struct DocumentedApp;

async fn json_of(resp: nest_rs_testing::TestResponse) -> Value {
    let body = resp.0.into_body().into_bytes().await.expect("a body");
    serde_json::from_slice(&body).expect("a JSON body")
}

/// RFC 9728 §3.2's `200` says what a client parses: each member sent, and the
/// optional ones that a resource advertising nothing leaves out are not required.
#[tokio::test]
async fn the_metadata_route_documents_the_body_it_sends() {
    let app = TestApp::for_module::<DocumentedApp>()
        .await
        .expect("the documented app boots");

    let live = app.http().get(WELL_KNOWN_PATH).send().await;
    live.assert_status_is_ok();
    live.assert_header(header::CONTENT_TYPE, "application/json");
    let sent = json_of(live).await;
    let doc = json_of(app.http().get("/api-json").send().await).await;
    let answer = &doc["paths"][WELL_KNOWN_PATH]["get"]["responses"]["200"];
    assert_eq!(
        answer["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/ProtectedResourceMetadata",
        "{answer}",
    );
    let schema = &doc["components"]["schemas"]["ProtectedResourceMetadata"];
    let properties = schema["properties"].as_object().expect("properties");
    for member in sent.as_object().expect("an object").keys() {
        assert!(properties.contains_key(member), "{member}: {schema}");
    }
    assert_eq!(
        schema["required"],
        serde_json::json!([
            "resource",
            "authorization_servers",
            "bearer_methods_supported"
        ]),
        "{schema}",
    );
}
