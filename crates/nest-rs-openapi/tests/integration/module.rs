//! Covers `src/module.rs` — the composition contract `OpenApiModule` publishes.

use nest_rs_config::Surface;
use nest_rs_core::{Layer, async_trait, injectable, input, module};
use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor};
use nest_rs_http::Multipart;
use nest_rs_http::StatusCode;
use nest_rs_http::{
    ApiVersioning, Created, Header, HttpConfig, HttpModule, HttpSecurityHeaders, Json, Paginated,
    UploadedFile, controller, routes, upload,
};
use nest_rs_openapi::{OpenApiConfig, OpenApiModule, OpenApiSetup};
use nest_rs_testing::TestApp;
use serde_json::{Value, json};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct TokenForm {
    grant_type: String,
}

#[controller(path = "/widgets")]
struct WidgetsController;

#[routes]
impl WidgetsController {
    #[get("/")]
    #[public]
    async fn list(&self) -> String {
        "[]".into()
    }

    #[get("/legacy")]
    #[public]
    #[redirect("/widgets", 301)]
    async fn legacy(&self) {}

    #[get("/feed")]
    #[public]
    #[response_header("cache-control", "public, max-age=60")]
    async fn feed(&self) -> String {
        "[]".into()
    }

    #[get("/catalog")]
    #[public]
    #[api(description = "Use `GET /widgets`.", deprecated = "2026-10-08")]
    async fn catalog(&self) -> String {
        "[]".into()
    }

    #[post("/token")]
    #[public]
    async fn token(&self, body: nest_rs_http::Form<TokenForm>) -> String {
        body.0.grant_type
    }

    #[post("/import")]
    #[public]
    #[api(multipart = ImportForm, response_content_type = "text/csv")]
    async fn import(&self, trace: Header<Trace>, form: Multipart) -> String {
        let _ = form;
        trace.into_inner().request_id
    }

    #[post("/covers")]
    #[public]
    async fn cover(&self, cover: CoverDto) -> String {
        format!("{} {:?}", cover.title, cover.file)
    }

    #[post("/covers/optional")]
    #[public]
    async fn optional_cover(&self, cover: nest_rs_http::Result<OptionalCoverDto>) -> String {
        cover.map(|cover| cover.file.is_some()).is_ok().to_string()
    }

    #[post("/")]
    #[public]
    async fn create(&self) -> nest_rs_http::Result<Created<Json<Widget>>> {
        Ok(Created::at(
            7,
            Json(Widget {
                name: "gear".into(),
            }),
        ))
    }

    #[get("/pages")]
    #[public]
    async fn pages(&self) -> nest_rs_http::Result<Paginated<Json<Vec<Widget>>>> {
        Ok(Paginated::new(Json(Vec::new()), 20, None::<u32>))
    }
}

#[derive(serde::Serialize, schemars::JsonSchema)]
struct Widget {
    name: String,
}

#[input]
struct Trace {
    #[serde(rename = "X-Request-Id")]
    request_id: String,
    #[serde(rename = "X-Retry-Count")]
    retry: Option<u32>,
}

#[input]
struct ImportForm {
    #[schemars(extend("format" = "binary"))]
    file: String,
}

/// A widget's cover.
#[upload]
struct CoverDto {
    #[validate(length(max = 80))]
    title: String,
    /// The picture.
    #[file(max_bytes = 2 * 1024 * 1024, accept = ["image/png", "image/jpeg"])]
    file: UploadedFile,
}

#[upload]
struct OptionalCoverDto {
    #[file(max_bytes = 1024, accept = ["image/png"])]
    file: Option<UploadedFile>,
}

fn openapi(enabled: Surface) -> OpenApiSetup {
    OpenApiModule::for_root(OpenApiConfig {
        enabled,
        title: "Widget API".into(),
        version: "9.9.9".into(),
        ..OpenApiConfig::default()
    })
}

#[module(imports = [openapi(Surface::Open)], providers = [WidgetsController])]
struct DocumentedApp;

#[module(imports = [openapi(Surface::Closed)], providers = [WidgetsController])]
struct UndocumentedApp;

#[module(imports = [OpenApiModule], providers = [WidgetsController])]
struct UnpinnedApp;

/// One field pinned, as the docs teach: the documentation stays a development
/// surface.
fn pinned_over_the_profile() -> OpenApiSetup {
    OpenApiModule::for_root(OpenApiConfig {
        title: "Profile API".into(),
        ..OpenApiConfig::default()
    })
}

#[module(imports = [pinned_over_the_profile()], providers = [WidgetsController])]
struct PinnedOverTheProfileApp;

#[tokio::test]
async fn the_test_profile_serves_the_documentation_unpinned_or_pinned_over_the_default() {
    let unpinned = TestApp::for_module::<UnpinnedApp>().await.expect("boots");
    for path in ["/api-json", "/api"] {
        unpinned.http().get(path).send().await.assert_status_is_ok();
    }

    let pinned = TestApp::for_module::<PinnedOverTheProfileApp>()
        .await
        .expect("boots");
    let resp = pinned.http().get("/api-json").send().await;
    resp.assert_status_is_ok();
    let document: Value = resp.json().await.value().deserialize();
    assert_eq!(document["info"]["title"], "Profile API");
}

/// A feature configuring the module as the app does.
#[module(imports = [OpenApiModule], providers = [WidgetsController])]
struct ConfiguringWidgetsModule;

/// A feature declaring the dependency bare.
#[module(imports = [OpenApiModule], providers = [WidgetsController])]
struct BareWidgetsModule;

#[module(imports = [OpenApiModule, ConfiguringWidgetsModule])]
struct TwiceConfiguredApp;

#[module(imports = [BareWidgetsModule, OpenApiModule])]
struct BareBesideTheConfiguredApp;

/// The document mounts once and answers, imported by `M`.
async fn mounts_once<M: nest_rs_core::Module>() {
    let app = TestApp::for_module::<M>()
        .await
        .unwrap_or_else(|refused| panic!("one document for both imports: {refused:#}"));

    assert_eq!(
        nest_rs_core::Discovery::new(app.container())
            .meta::<nest_rs_http::HttpEndpointMeta>()
            .len(),
        1
    );
    app.http()
        .get("/api-json")
        .send()
        .await
        .assert_status_is_ok();
}

#[tokio::test]
async fn two_imports_mount_the_documentation_once() {
    mounts_once::<TwiceConfiguredApp>().await;
}

#[tokio::test]
async fn a_bare_import_beside_the_configured_one_mounts_the_documentation_once() {
    mounts_once::<BareBesideTheConfiguredApp>().await;
}

#[tokio::test]
async fn the_documented_import_serves_a_document_describing_the_app() {
    let app = TestApp::for_module::<DocumentedApp>()
        .await
        .expect("importing OpenApiModule is the whole wiring");

    let resp = app.http().get("/api-json").send().await;
    resp.assert_status_is_ok();

    let body = resp.0.into_body().into_bytes().await.expect("a body");
    let doc: Value = serde_json::from_slice(&body).expect("/api-json is JSON");

    // The patch digit follows upstream; `3.1` is the contract.
    let version = doc["openapi"].as_str().expect("an openapi version");
    assert!(
        version.starts_with("3.1."),
        "an OpenAPI 3.1 document, got `{version}`: {doc}",
    );
    assert_eq!(
        doc["info"]["title"], "Widget API",
        "the pinned config reaches the info block",
    );
    assert_eq!(doc["info"]["version"], "9.9.9");
    assert!(
        doc["paths"]["/widgets"]["get"].is_object(),
        "the document describes the controller actually linked in: {doc}",
    );

    let moved = &doc["paths"]["/widgets/legacy"]["get"]["responses"]["301"];
    assert_eq!(
        moved["headers"]["Location"]["schema"]["format"], "uri-reference",
        "the redirect's own header reaches the served document: {moved}",
    );
    assert!(
        doc["paths"]["/widgets"]["get"]["responses"]["200"]
            .get("headers")
            .is_none(),
        "a route that sends no Location declares none: {doc}",
    );
}

/// A typed answer says its status and its headers through the return type,
/// with no `#[http_code]` and no `#[api(response = …)]` beside it.
#[tokio::test]
async fn a_created_and_a_paginated_answer_document_their_status_their_header_and_their_body() {
    let app = TestApp::for_module::<DocumentedApp>().await.expect("boots");
    let resp = app.http().get("/api-json").send().await;
    resp.assert_status_is_ok();
    let doc: Value = resp.json().await.value().deserialize();

    let created = &doc["paths"]["/widgets"]["post"]["responses"];
    assert!(created.get("200").is_none(), "{created}");
    assert_eq!(
        created["201"]["headers"]["Location"]["schema"]["format"], "uri-reference",
        "{created}",
    );
    assert!(
        created["201"]["content"]["application/json"]["schema"].is_object(),
        "the body inside `Created` is documented: {created}",
    );

    let page = &doc["paths"]["/widgets/pages"]["get"]["responses"]["200"];
    assert!(page["headers"]["Link"].is_object(), "{page}");
    assert!(
        page["content"]["application/json"]["schema"].is_object(),
        "the body inside `Paginated` is documented: {page}",
    );
}

#[tokio::test]
async fn a_public_route_states_its_opening_and_the_headers_it_always_sends() {
    let app = TestApp::for_module::<DocumentedApp>().await.expect("boots");
    let resp = app.http().get("/api-json").send().await;
    let body = resp.0.into_body().into_bytes().await.expect("a body");
    let doc: Value = serde_json::from_slice(&body).expect("/api-json is JSON");
    let feed = &doc["paths"]["/widgets/feed"]["get"];

    assert_eq!(
        feed["security"],
        serde_json::json!([]),
        "`#[public]` is an explicit opening in the document too: {feed}",
    );
    let header = &feed["responses"]["200"]["headers"]["cache-control"];
    assert_eq!(header["schema"]["const"], "public, max-age=60", "{feed}");

    let served = app.http().get("/widgets/feed").send().await;
    served.assert_header_all("cache-control", ["public, max-age=60"]);
}

#[tokio::test]
async fn a_deprecated_route_says_so_in_the_document_and_on_every_answer() {
    let app = TestApp::for_module::<DocumentedApp>().await.expect("boots");
    let resp = app.http().get("/api-json").send().await;
    let body = resp.0.into_body().into_bytes().await.expect("a body");
    let doc: Value = serde_json::from_slice(&body).expect("/api-json is JSON");
    let catalog = &doc["paths"]["/widgets/catalog"]["get"];
    assert_eq!(catalog["deprecated"], true, "{catalog}");
    assert_eq!(
        catalog["responses"]["200"]["headers"]["Deprecation"]["schema"]["const"], "@1791417600",
        "{catalog}",
    );

    let served = app.http().get("/widgets/catalog").send().await;
    served.assert_status_is_ok();
    served.assert_header("deprecation", "@1791417600");
    let current = app.http().get("/widgets/feed").send().await;
    assert!(current.0.headers().get("deprecation").is_none());
}

#[tokio::test]
async fn the_document_describes_headers_multipart_bodies_and_streamed_responses() {
    let app = TestApp::for_module::<DocumentedApp>().await.expect("boots");
    let resp = app.http().get("/api-json").send().await;
    let body = resp.0.into_body().into_bytes().await.expect("a body");
    let doc: Value = serde_json::from_slice(&body).expect("/api-json is JSON");
    let import = &doc["paths"]["/widgets/import"]["post"];

    let headers: Vec<(&str, bool)> = import["parameters"]
        .as_array()
        .expect("the operation has parameters")
        .iter()
        .filter(|p| p["in"] == "header")
        .map(|p| {
            (
                p["name"].as_str().expect("a name"),
                p["required"].as_bool().expect("a required flag"),
            )
        })
        .collect();
    assert_eq!(
        headers,
        [("X-Request-Id", true), ("X-Retry-Count", false)],
        "the headers the handler reads are documented as it reads them: {import}",
    );
    assert!(
        import["responses"]["400"].is_object(),
        "a required header is a 400 the operation can produce: {import}",
    );

    let form = &import["requestBody"]["content"]["multipart/form-data"]["schema"];
    assert!(
        form["$ref"] == "#/components/schemas/ImportForm" || form.is_object(),
        "the declared parts reach the document: {import}",
    );
    assert_eq!(
        doc["components"]["schemas"]["ImportForm"]["properties"]["file"]["format"], "binary",
        "and a file part is typed as one",
    );

    let ok = &import["responses"]["200"]["content"];
    assert_eq!(
        ok["text/csv"]["schema"]["type"], "string",
        "a declared media type carries a body schema: {import}",
    );
    assert!(
        ok.get("application/json").is_none(),
        "and replaces the JSON default: {import}",
    );
}

#[tokio::test]
async fn the_swagger_ui_and_its_assets_are_served() {
    let app = TestApp::for_module::<DocumentedApp>().await.expect("boots");

    let page = app.http().get("/api").send().await;
    page.assert_status_is_ok();
    let policy = page
        .0
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .expect("the page states its own policy")
        .to_owned();
    assert!(
        policy.contains("script-src 'self'") && policy.contains("connect-src 'self'"),
        "{policy}",
    );
    for asset in [
        "/api/swagger-ui-bundle.js",
        "/api/swagger-ui-standalone-preset.js",
        "/api/swagger-initializer.js",
        "/api/swagger-ui.css",
    ] {
        app.http().get(asset).send().await.assert_status_is_ok();
    }
}

/// The policy a deployment sets for every response the app serves.
const DEPLOYMENT_POLICY: &str = "default-src 'self'";

#[module(
    imports = [
        openapi(Surface::Open),
        HttpModule::for_root(HttpConfig {
            security_headers: HttpSecurityHeaders {
                content_security_policy: Some(DEPLOYMENT_POLICY.into()),
                ..HttpSecurityHeaders::default()
            },
            ..HttpConfig::default()
        }),
    ],
    providers = [WidgetsController],
)]
struct StrictPolicyApp;

/// A deployment's global policy is the default: the documentation page keeps
/// its own, stricter one, and a response stating none gets the deployment's.
#[tokio::test]
async fn the_openapi_ui_keeps_its_csp_under_a_global_one() {
    let app = TestApp::for_module::<StrictPolicyApp>()
        .await
        .expect("boots");

    let page = app.http().get("/api").send().await;
    page.assert_status_is_ok();
    let stated: Vec<_> = page
        .0
        .headers()
        .get_all("content-security-policy")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect();
    assert_eq!(stated.len(), 1, "one policy, the page's own: {stated:?}");
    assert!(
        stated[0].contains("script-src 'self'") && stated[0].contains("frame-ancestors 'none'"),
        "{stated:?}",
    );

    let widgets = app.http().get("/widgets").send().await;
    widgets.assert_status_is_ok();
    widgets.assert_header("content-security-policy", DEPLOYMENT_POLICY);
}

#[tokio::test]
async fn disabled_serves_neither_endpoint() {
    let app = TestApp::for_module::<UndocumentedApp>()
        .await
        .expect("a disabled module still boots — it is an opt-out, not an error");

    for path in ["/api-json", "/api", "/api/swagger-ui-bundle.js"] {
        assert_eq!(
            app.http().get(path).send().await.0.status(),
            StatusCode::NOT_FOUND,
            "`{path}` must not answer when the documentation is disabled",
        );
    }
}

#[module(
    imports = [
        openapi(Surface::Open),
        HttpModule::for_root(HttpConfig {
            versioning: ApiVersioning::Header,
            default_version: Some("9".into()),
            ..HttpConfig::default()
        }),
    ],
    providers = [WidgetsController],
)]
struct MisversionedApp;

#[tokio::test]
async fn a_default_version_nothing_declares_fails_the_boot() {
    let err = TestApp::for_module::<MisversionedApp>()
        .await
        .err()
        .expect("a default version no controller declares is a boot failure")
        .to_string();
    assert!(
        err.contains(&nest_rs_config::var_name("http", "DEFAULT_VERSION")),
        "the boot failure names the variable to change: {err}",
    );
    assert!(
        err.contains("#[controller(version"),
        "and the decorator that would declare it: {err}",
    );
}

#[injectable]
#[derive(Default, Layer)]
struct DenyEveryone;

#[async_trait]
impl Guard for DenyEveryone {
    async fn check_http(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Err(Denial::unauthorized("no"))
    }

    async fn check(&self, _cx: &mut nest_rs_core::UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<nest_rs_http::HttpView> for DenyEveryone {}

#[module(imports = [openapi(Surface::Open)], providers = [WidgetsController, DenyEveryone])]
struct GuardedApp;

#[module(imports = [GuardedApp], providers = [GlobalGuards<(DenyEveryone,)>])]
struct TheDocumentationEndpointsIgnoreTheGlobalGuardChainApp;

#[tokio::test]
async fn the_documentation_endpoints_ignore_the_global_guard_chain() {
    let app = TestApp::builder()
        .module::<TheDocumentationEndpointsIgnoreTheGlobalGuardChainApp>()
        .build()
        .await
        .expect("boots");

    app.http()
        .get("/widgets")
        .send()
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    app.http()
        .get("/api-json")
        .send()
        .await
        .assert_status_is_ok();
}

#[controller(path = "/", version = "1")]
struct RootCatchAllController;

#[routes]
impl RootCatchAllController {
    #[get("/{*rest}")]
    #[public]
    async fn anything(&self) -> String {
        "root-catch-all".into()
    }
}

#[module(
    imports = [
        openapi(Surface::Open),
        HttpModule::for_root(HttpConfig {
            versioning: ApiVersioning::Header,
            default_version: Some("1".into()),
            ..HttpConfig::default()
        }),
    ],
    providers = [RootCatchAllController],
)]
struct CatchAllApp;

#[tokio::test]
async fn a_versioned_root_catch_all_does_not_swallow_the_documents_own_addresses() {
    let logs = nest_rs_testing::LogCapture::install();
    let app = TestApp::for_module::<CatchAllApp>()
        .await
        .expect("boots with a versioned root controller beside the documentation");

    let omitted = logs.find(
        "nest_rs::openapi",
        "route omitted from the document: an OpenAPI path template names one \
         segment's value, so a catch-all or a literal brace cannot be described",
    );
    assert!(
        !omitted.is_empty(),
        "the catch-all is reported: {:#?}",
        logs.events()
    );
    for event in &omitted {
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("method").as_deref(), Some("anything"));
        assert!(event.field("host").is_some(), "{:?}", event.fields);
        assert!(
            event.field("path").is_some_and(|p| p.contains("*rest")),
            "the event names the path it could not template, got {:?}",
            event.fields,
        );
    }

    for path in ["/api", "/api-json", "/api/swagger-ui.css"] {
        let resp = app.http().get(path).send().await;
        let status = resp.0.status();
        let body = resp.0.into_body().into_string().await.unwrap_or_default();
        assert_eq!(status, StatusCode::OK, "`{path}` still answers");
        assert!(
            !body.contains("root-catch-all"),
            "`{path}` is the documentation's, not the catch-all's: {body}",
        );
    }

    let resp = app.http().get("/anything-else").send().await;
    resp.assert_status_is_ok();
    resp.assert_text("root-catch-all").await;
}

#[tokio::test]
async fn a_form_encoded_body_is_described_as_one() {
    let app = TestApp::for_module::<DocumentedApp>().await.expect("boots");
    let document: Value = app
        .http()
        .get("/api-json")
        .send()
        .await
        .json()
        .await
        .value()
        .deserialize();

    let body = &document["paths"]["/widgets/token"]["post"]["requestBody"];
    assert!(
        !body.is_null(),
        "a form-encoded route declares a body: {}",
        serde_json::to_string_pretty(&document["paths"]["/widgets/token"]).unwrap_or_default(),
    );
    let content = &body["content"]["application/x-www-form-urlencoded"];
    assert!(
        !content.is_null(),
        "under the media type the wire actually carries: {body}",
    );
    assert!(
        content["schema"]["$ref"].is_string() || content["schema"]["properties"].is_object(),
        "and carrying the form's own shape: {content}",
    );
}

#[module(
    imports = [
        OpenApiModule::for_root(OpenApiConfig {
            enabled: Surface::Open,
            emit: Surface::Open,
            emit_path: unwritable_document_path(),
            ..OpenApiConfig::default()
        }),
    ],
    providers = [WidgetsController],
)]
struct UnwritableDocumentApp;

fn unwritable_document_path() -> std::path::PathBuf {
    std::env::temp_dir()
        .join(format!("nest_rs_openapi_absent_{}", std::process::id()))
        .join("openapi.json")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_document_emit_that_cannot_write_warns_and_still_serves() {
    // Global: the write runs on a `spawn_blocking` thread a thread-local capture cannot see.
    let logs = nest_rs_testing::LogCapture::install_global();

    let app = TestApp::for_module::<UnwritableDocumentApp>()
        .await
        .expect("a failed document write is never a boot failure");

    let resp = app.http().get("/api-json").send().await;
    resp.assert_status_is_ok();

    for _ in 0..200 {
        if !logs
            .find(nest_rs_openapi::TARGET, "failed to write OpenAPI document")
            .is_empty()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }

    let event = logs.expect_one(nest_rs_openapi::TARGET, "failed to write OpenAPI document");
    assert_eq!(event.level, "warn");
    assert_eq!(
        event.field("path").as_deref(),
        unwritable_document_path().to_str(),
        "the event names the file that did not get written — the whole path, \
         since `openapi.json` is what every one of them ends with: {:?}",
        event.fields,
    );
    assert!(
        event.field("error").is_some(),
        "and why, got {:?}",
        event.fields,
    );
    assert!(
        logs.find(nest_rs_openapi::TARGET, "wrote OpenAPI document")
            .is_empty(),
        "the success line and the failure line are exclusive: {:#?}",
        logs.events(),
    );
}

// A relative `emit_path` is the app crate's, the one `#[nest_rs_core::main]`
// expanded in, whatever directory the process runs from.

/// Relative and per-process: no directory is named until the boot resolves it.
fn relative_document_path() -> std::path::PathBuf {
    format!("nest_rs_openapi_relative_{}.json", std::process::id()).into()
}

fn landed_document_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(relative_document_path())
}

#[module(
    imports = [
        OpenApiModule::for_root(OpenApiConfig {
            enabled: Surface::Open,
            emit: Surface::Open,
            emit_path: relative_document_path(),
            ..OpenApiConfig::default()
        }),
    ],
    providers = [WidgetsController],
)]
struct RelativeDocumentApp;

/// Where a pin of the path alone writes the document, per process.
fn by_profile_document_path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "nest_rs_openapi_by_profile_{}.json",
        std::process::id()
    ))
}

/// One field pinned: the documentation and its emit stay the profile's.
#[module(
    imports = [
        OpenApiModule::for_root(OpenApiConfig {
            emit_path: by_profile_document_path(),
            ..OpenApiConfig::default()
        }),
    ],
    providers = [WidgetsController],
)]
struct EmitPathPinnedApp;

#[test]
fn a_pin_over_the_default_serves_nothing_in_a_deployment() {
    for profile in ["staging", "production", ""] {
        in_profile(profile, || async {
            let logs = nest_rs_testing::LogCapture::install();
            let app = TestApp::for_module::<PinnedOverTheProfileApp>()
                .await
                .unwrap_or_else(|refused| panic!("{profile:?} boots: {refused:#}"));
            for path in ["/api-json", "/api"] {
                app.http()
                    .get(path)
                    .send()
                    .await
                    .assert_status(StatusCode::NOT_FOUND);
            }
            logs.expect_none(
                nest_rs_openapi::TARGET,
                "OpenAPI documentation endpoints are enabled and public outside a dev profile",
            );
        });
    }
}

#[test]
fn a_pin_over_the_default_writes_the_document_under_development() {
    let path = Removed(by_profile_document_path());
    in_profile("development", || async {
        let _app = TestApp::for_module::<EmitPathPinnedApp>()
            .await
            .expect("the documentation boots");
        nest_rs_testing::wait_until(std::time::Duration::from_secs(5), || {
            std::fs::read_to_string(&path.0).is_ok_and(|text| text.ends_with('\n'))
        })
        .await;
    });
}

/// Removes its file when dropped, so a failed run leaves none in the crate.
struct Removed(std::path::PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[nest_rs_core::main]
async fn boot_emitting_relatively() {
    let _app = TestApp::for_module::<RelativeDocumentApp>()
        .await
        .expect("the documentation boots and emits its document");
    // The write runs on a blocking thread; its last byte is the newline.
    nest_rs_testing::wait_until(std::time::Duration::from_secs(5), || {
        std::fs::read_to_string(landed_document_path()).is_ok_and(|text| text.ends_with('\n'))
    })
    .await;
}

#[test]
fn a_relative_emit_path_lands_in_the_crate_main_expanded_in() {
    let elsewhere =
        std::env::temp_dir().join(format!("nest_rs_openapi_cwd_{}", std::process::id()));
    std::fs::create_dir_all(&elsewhere).expect("a working directory of its own");
    std::env::set_current_dir(&elsewhere).expect("the process runs from it");
    let landed = Removed(landed_document_path());

    boot_emitting_relatively();
    // `main`'s panic hook outlives it, reporting to a console nothing drains.
    drop(std::panic::take_hook());

    let document: Value = serde_json::from_str(
        &std::fs::read_to_string(&landed.0)
            .expect("the document lands beside the manifest of the crate `main` expanded in"),
    )
    .expect("the whole document");
    assert!(document["paths"]["/widgets"].is_object(), "{document}");
    assert!(
        !elsewhere.join(relative_document_path()).exists(),
        "never under the working directory",
    );
    let _ = std::fs::remove_dir_all(&elsewhere);
}

/// The documentation pinned open outside a dev profile is honoured, and the
/// boot mounting it says so.
#[test]
fn a_pin_opening_the_documentation_in_production_is_said_at_boot() {
    let logs = in_profile("production", || async {
        let logs = nest_rs_testing::LogCapture::install();
        let app = TestApp::for_module::<DocumentedApp>()
            .await
            .unwrap_or_else(|refused| panic!("an explicit opening is honoured: {refused:#}"));
        app.http()
            .get("/api-json")
            .send()
            .await
            .assert_status_is_ok();
        logs
    });
    let event = logs.expect_one(
        nest_rs_openapi::TARGET,
        "OpenAPI documentation endpoints are enabled and public outside a dev profile",
    );
    assert_eq!(event.level, "warn");
    assert_eq!(event.field("environment").as_deref(), Some("production"));
}

/// Runs `boot` in a process that declares `profile`, which the boot reads off
/// the process environment `figment::Jail` scopes.
#[expect(
    clippy::result_large_err,
    reason = "figment::Jail fixes the closure's error type"
)]
fn in_profile<F: std::future::Future>(profile: &str, boot: impl FnOnce() -> F) -> F::Output {
    let mut out = None;
    figment::Jail::expect_with(|jail| {
        jail.set_env(nest_rs_config::Environment::var_name(), profile);
        out = Some(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(boot()),
        );
        Ok(())
    });
    out.expect("the jailed boot ran")
}

#[tokio::test]
async fn an_upload_documents_its_files_size_and_types() {
    let app = TestApp::for_module::<DocumentedApp>().await.expect("boots");
    let resp = app.http().get("/api-json").send().await;
    let doc: Value = resp.json().await.value().deserialize();
    let form = |path: &str| {
        let operation = &doc["paths"][path]["post"];
        for status in ["400", "413", "415"] {
            assert!(operation["responses"][status].is_object(), "{operation}");
        }
        operation["requestBody"]["content"]["multipart/form-data"].clone()
    };

    assert_eq!(
        doc["paths"]["/widgets/covers"]["post"]["requestBody"]["description"],
        "`file` is sent last, after every other field.",
    );
    assert_eq!(
        form("/widgets/covers"),
        json!({
            "schema": { "$ref": "#/components/schemas/CoverDto" },
            "encoding": { "file": { "contentType": "image/png, image/jpeg" } },
        }),
    );
    assert_eq!(
        doc["components"]["schemas"]["CoverDto"],
        json!({
            "type": "object",
            "description": "A widget's cover.",
            "properties": {
                "title": { "type": "string", "maxLength": 80 },
                "file": {
                    "type": "string",
                    "description": "The picture.",
                    "format": "binary",
                    "maxLength": 2 * 1024 * 1024,
                },
            },
            "required": ["title", "file"],
            "additionalProperties": false,
        }),
    );

    let optional = form("/widgets/covers/optional");
    assert_eq!(optional["encoding"]["file"]["contentType"], "image/png");
    let schema = &doc["components"]["schemas"]["OptionalCoverDto"];
    assert_eq!(
        (&schema["properties"]["file"]["type"], &schema["required"]),
        (&json!("string"), &Value::Null),
        "a file left out is no `null`: {schema}",
    );
}
