//! [`ThrottlerGuard`] bound **globally** reads a route's `#[meta(Throttle)]`
//! (`src/guard.rs`), and bounds its store by `HIT_TIMEOUT` on every edge.
//!
//! The module default is pinned generously (60/minute), so a `429` on the third
//! request can only come from the route's own declaration. The stalled stores
//! run on paused time, so the eighteen seconds cost nothing; a store that errs
//! or panics is refused for the window like one that never answers.

use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::{
    Collecting, Container, ContainerBuilder, Handler, Module, Peer, Registering, ServedAddress,
    UnitView, async_trait, module,
};
use nest_rs_encryption::{EncryptionConfig, EncryptionKey};
use nest_rs_guards::{GlobalGuards, Guard};
use nest_rs_http::StatusCode;
use nest_rs_http::{HttpConfig, HttpModule, controller, routes};
use nest_rs_testing::{CapturedEvent, LogCapture, TestApp};
use nest_rs_throttler::{
    BACKEND_REMEDY, Decision, HIT_TIMEOUT, Throttle, ThrottlerConfig, ThrottlerGuard,
    ThrottlerModule, ThrottlerStore, ThrottlerStoreError,
};

/// The one line a refusal of `reason` filed: the edge's, on the throttler's
/// target.
fn the_denial(logs: &LogCapture, reason: &str) -> CapturedEvent {
    let mut lines = denials(logs, reason);
    assert_eq!(
        lines.len(),
        1,
        "expected one `{reason}` denial on the throttler's target, captured: {:#?}",
        logs.events(),
    );
    lines.remove(0)
}

/// Every line a refusal of `reason` filed.
fn denials(logs: &LogCapture, reason: &str) -> Vec<CapturedEvent> {
    logs.events()
        .into_iter()
        .filter(|line| line.target == nest_rs_throttler::TARGET)
        .filter(|line| line.message.starts_with("guard denied the "))
        .filter(|line| line.field("reason").as_deref() == Some(reason))
        .collect()
}

#[controller(path = "/rated")]
struct RatedController;

// No `#[use_guards]` at either scope: the pool alone reaches these routes, and
// identifies no one, so each says what it opens.
#[routes]
impl RatedController {
    /// Two per minute, declared on the route and nowhere else.
    #[get("/strict")]
    #[public]
    #[meta(Throttle::per_minute(2))]
    async fn strict(&self) -> &'static str {
        "ok"
    }

    /// No `#[meta]` — the module default applies.
    #[get("/lenient")]
    #[public]
    async fn lenient(&self) -> &'static str {
        "ok"
    }

    /// Two per minute across every item: one route, one bucket.
    #[get("/items/{id}")]
    #[public]
    #[meta(Throttle::per_minute(2))]
    async fn item(&self) -> &'static str {
        "ok"
    }

    /// One per minute to read the posts…
    #[get("/posts")]
    #[public]
    #[meta(Throttle::per_minute(1))]
    async fn list_posts(&self) -> &'static str {
        "ok"
    }

    /// …and two to write one, at the same path.
    #[post("/posts")]
    #[public]
    #[meta(Throttle::per_minute(2))]
    async fn create_post(&self) -> &'static str {
        "ok"
    }
}

#[module(
    imports = [
        ThrottlerModule::for_root(ThrottlerConfig {
            limit: 60,
            window: Duration::from_secs(60),
        }),
    ],
    providers = [RatedController],
)]
struct RatedModule;

#[module(imports = [RatedModule], providers = [GlobalGuards<(ThrottlerGuard,)>])]
struct ThrottledApp;

/// The documented global wiring: the throttler in the app's imports, the guard
/// in the root's `GlobalGuards`, nothing on the controller.
async fn app() -> TestApp {
    TestApp::builder()
        .module::<ThrottledApp>()
        .build()
        .await
        .expect("importing ThrottlerModule provides the guard the pool names")
}

#[tokio::test]
async fn a_pooled_guard_reads_the_route_s_throttle_metadata() {
    let logs = nest_rs_testing::LogCapture::install();
    let app = app().await;

    app.http()
        .get("/rated/strict")
        .send()
        .await
        .assert_status_is_ok();
    app.http()
        .get("/rated/strict")
        .send()
        .await
        .assert_status_is_ok();

    // A `200` here would mean the pool ran with no route metadata attached.
    let denied = app.http().get("/rated/strict").send().await;
    denied.assert_status(StatusCode::TOO_MANY_REQUESTS);
    denied.assert_header_exist("retry-after");

    // The route, never the composite store key.
    let event = the_denial(&logs, "limit_exceeded");
    assert_eq!(event.level, "warn");
    assert!(
        event.field("path").is_some_and(|r| r.contains("/strict")),
        "the event names the route on its own field, got {:?}",
        event.fields,
    );
    assert!(
        event.field("retry_after_ms").is_some(),
        "the event carries the wait it told the client about, got {:?}",
        event.fields,
    );
}

/// The address a client is limited by is the one its refusal names, a header it
/// forged believed by neither.
#[tokio::test]
async fn an_attack_is_traced_to_its_source_by_the_line_of_a_rate_limit() {
    let logs = nest_rs_testing::LogCapture::install();
    let app = app().await;
    for _ in 0..3 {
        app.http()
            .get("/rated/strict")
            .peer_addr("203.0.113.7:40000".parse().expect("a socket address"))
            .header("x-forwarded-for", "198.51.100.9")
            .send()
            .await;
    }
    let event = the_denial(&logs, "limit_exceeded");
    assert_eq!(
        event.field("client_ip").as_deref(),
        Some("203.0.113.7"),
        "{:?}",
        event.fields
    );
}

/// The rated routes behind one listed proxy, `10.0.0.1`.
#[module(
    imports = [
        RatedModule,
        HttpModule::for_root(HttpConfig {
            trusted_proxies: vec!["10.0.0.1".parse().expect("an address")],
            ..HttpConfig::default()
        }),
    ],
    providers = [GlobalGuards<(ThrottlerGuard,)>],
)]
struct BehindAProxy;

/// Behind a listed proxy that names no client, the proxy is all the evidence
/// there is: a request's two lines read it alike, each naming the proxy.
#[tokio::test]
async fn a_denial_and_the_access_line_name_one_client_behind_a_proxy_that_names_none() {
    let logs = nest_rs_testing::LogCapture::install();
    let app = TestApp::for_module::<BehindAProxy>()
        .await
        .expect("the app boots");
    for _ in 0..3 {
        app.http()
            .get("/rated/strict")
            .peer_addr("10.0.0.1:40000".parse().expect("a socket address"))
            .send()
            .await;
    }
    let denial = the_denial(&logs, "limit_exceeded");
    let request = logs
        .find("nest_rs::operation", "http.request")
        .into_iter()
        .find(|line| line.trace_id == denial.trace_id)
        .expect("the denied request has its line");
    assert_eq!(request.field("client_ip").as_deref(), Some("10.0.0.1"));
    assert_eq!(denial.field("client_ip"), request.field("client_ip"));
}

/// What five requests to a route allowing two answer from a listed proxy, each
/// carrying a caller's own `X-Forwarded-For` line rotated and, after it, the
/// header the proxy wrote.
async fn a_caller_rotating_its_own_line_behind(proxy_writes: (&str, &str)) -> Vec<StatusCode> {
    let app = TestApp::builder()
        .module::<BehindAProxy>()
        .build()
        .await
        .expect("the app boots");
    let mut answered = Vec::new();
    for forged in 0..5 {
        let response = app
            .http()
            .get("/rated/strict")
            .peer_addr("10.0.0.1:40000".parse().unwrap())
            .header("x-forwarded-for", format!("198.51.100.{forged}"))
            .header(proxy_writes.0, proxy_writes.1)
            .send()
            .await;
        answered.push(response.0.status());
    }
    answered
}

/// What the caller rotates mints no bucket, behind a proxy adding its own line
/// after the caller's, and behind one writing `X-Real-IP` alone and passing the
/// caller's line through (nginx's `proxy_set_header X-Real-IP $remote_addr`).
#[tokio::test]
async fn a_caller_rotating_its_own_forwarding_line_mints_no_bucket() {
    for proxy_writes in [
        ("x-forwarded-for", "203.0.113.7"),
        ("x-real-ip", "203.0.113.7"),
    ] {
        assert_eq!(
            a_caller_rotating_its_own_line_behind(proxy_writes).await,
            [
                StatusCode::OK,
                StatusCode::OK,
                StatusCode::TOO_MANY_REQUESTS,
                StatusCode::TOO_MANY_REQUESTS,
                StatusCode::TOO_MANY_REQUESTS,
            ],
            "behind a proxy writing {proxy_writes:?}",
        );
    }
}

#[tokio::test]
async fn the_bucket_key_is_the_declared_template() {
    let logs = nest_rs_testing::LogCapture::install();
    let app = app().await;

    for item in ["/rated/items/1", "/rated/items/2"] {
        app.http().get(item).send().await.assert_status_is_ok();
    }
    // A third item, never asked for: the budget is the route's, not the path's.
    app.http()
        .get("/rated/items/3")
        .send()
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);

    let event = the_denial(&logs, "limit_exceeded");
    assert!(
        event
            .field("path")
            .is_some_and(|route| route.ends_with("/items/{id}")),
        "the bucket is named as the route declares it, got {:?}",
        event.fields,
    );
}

#[tokio::test]
async fn two_verbs_of_one_path_keep_their_own_budgets() {
    let app = app().await;

    app.http()
        .get("/rated/posts")
        .send()
        .await
        .assert_status_is_ok();
    app.http()
        .get("/rated/posts")
        .send()
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
    for _ in 0..2 {
        app.http()
            .post("/rated/posts")
            .send()
            .await
            .assert_status_is_ok();
    }
    app.http()
        .post("/rated/posts")
        .send()
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_head_counts_against_the_get_route_that_serves_it() {
    let app = app().await;

    for _ in 0..2 {
        app.http()
            .head("/rated/strict")
            .send()
            .await
            .assert_status_is_ok();
    }
    app.http()
        .get("/rated/strict")
        .send()
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn a_route_with_no_metadata_falls_back_to_the_module_default() {
    let app = app().await;

    // What makes the sibling test's `429` attributable to the metadata rather
    // than to a low default the deployment supplied.
    for _ in 0..3 {
        app.http()
            .get("/rated/lenient")
            .send()
            .await
            .assert_status_is_ok();
    }
}

/// A store that never answers — a backend holding every command, a network
/// dropping them without a reset.
#[derive(Default)]
struct StalledStore;

#[async_trait]
impl ThrottlerStore for StalledStore {
    async fn hit(&self, _key: &str, _limit: Throttle) -> Result<Decision, ThrottlerStoreError> {
        std::future::pending().await
    }
}

/// A store that answers just inside the guard's bound, as a store running out
/// its own budget does.
#[derive(Default)]
struct SlowStore;

#[async_trait]
impl ThrottlerStore for SlowStore {
    async fn hit(&self, _key: &str, _limit: Throttle) -> Result<Decision, ThrottlerStoreError> {
        tokio::time::sleep(HIT_TIMEOUT - Duration::from_millis(1)).await;
        Ok(Decision::allowed())
    }
}

/// What the failing store's backend says, which the guard's line carries.
const STORE_FAILURE: &str = "the counter's backend refused the connection";

/// A store that cannot count and says why — its backend refusing the
/// connection.
#[derive(Default)]
struct FailingStore;

#[async_trait]
impl ThrottlerStore for FailingStore {
    async fn hit(&self, _key: &str, _limit: Throttle) -> Result<Decision, ThrottlerStoreError> {
        Err(ThrottlerStoreError::new(std::io::Error::other(
            STORE_FAILURE,
        )))
    }
}

/// Binds `S` the way a store's own module does, a declared factory carrying the
/// port's remedy, over the key a store outside the process is counted in under.
struct StoreModule<S>(std::marker::PhantomData<S>);

impl<S: ThrottlerStore + Default> Module for StoreModule<S> {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }

    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder
            .provide(EncryptionConfig {
                key: Some(EncryptionKey::new([7; 32])),
                ..EncryptionConfig::default()
            })
            .provide_declared_factory::<Arc<dyn ThrottlerStore>, _, _>(BACKEND_REMEDY, |_| async {
                Ok(Arc::new(S::default()) as Arc<dyn ThrottlerStore>)
            })
    }
}

/// A store whose `hit` unwinds — a poisoned lock, an `unwrap` on its client's
/// error.
#[derive(Default)]
struct PanickingStore;

#[async_trait]
impl ThrottlerStore for PanickingStore {
    async fn hit(&self, _key: &str, _limit: Throttle) -> Result<Decision, ThrottlerStoreError> {
        panic!("the store's client unwound")
    }
}

type StalledStoreModule = StoreModule<StalledStore>;
type SlowStoreModule = StoreModule<SlowStore>;
type FailingStoreModule = StoreModule<FailingStore>;
type PanickingStoreModule = StoreModule<PanickingStore>;

/// A store keeping its counters in this process, so the guard hands it each key as built,
/// which it records.
#[derive(Default)]
struct RecordedKeys(parking_lot::Mutex<Vec<String>>);

#[async_trait]
impl ThrottlerStore for RecordedKeys {
    async fn hit(&self, key: &str, _limit: Throttle) -> Result<Decision, ThrottlerStoreError> {
        self.0.lock().push(key.to_owned());
        Ok(Decision::allowed())
    }

    fn in_process(&self) -> bool {
        true
    }
}

impl RecordedKeys {
    /// Every key handed over since the last read, in order.
    fn taken(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock())
    }

    /// The key of the one hit made since the last read.
    fn the_one(&self) -> String {
        let mut keys = self.taken();
        assert_eq!(keys.len(), 1, "one unit, one hit: {keys:?}");
        keys.remove(0)
    }
}

/// `M` booted over a store recording each key its guard hands over.
async fn recorded<M: Module + 'static>() -> (TestApp, Arc<RecordedKeys>) {
    let keys = Arc::new(RecordedKeys::default());
    let app = TestApp::builder()
        .module::<M>()
        .override_dyn::<dyn ThrottlerStore>(keys.clone())
        .build()
        .await
        .expect("the app boots over a recording store");
    (app, keys)
}

/// A view stating where a unit declared by hand is served.
struct Served(ServedAddress<'static>);

impl UnitView for Served {
    fn served_address(&self) -> Option<ServedAddress<'_>> {
        Some(self.0)
    }
}

/// The key `app`'s guard builds for the unit `site` declares, served at `served`, on no
/// connection: the guard's own entry, so a test states a unit and never a key's format.
async fn stated_key(
    app: &TestApp,
    keys: &RecordedKeys,
    site: &'static Handler,
    served: ServedAddress<'static>,
) -> String {
    stated_key_from(app.container(), keys, site, served, None).await
}

/// The same, built by the guard `container` holds for the unit as `peer` sends it.
async fn stated_key_from(
    container: &Container,
    keys: &RecordedKeys,
    site: &'static Handler,
    served: ServedAddress<'static>,
    peer: Option<Peer>,
) -> String {
    let guard = container
        .get::<ThrottlerGuard>()
        .expect("ThrottlerModule registers the guard");
    let mut view = Served(served);
    let mut cx = nest_rs_core::__private::new_unit_context(site, &mut view, peer, None);
    guard
        .check(&mut cx)
        .await
        .unwrap_or_else(|denial| panic!("the recording store admits every hit: {denial:?}"));
    keys.the_one()
}

/// The line says what the refusal cannot: that the store never answered, and
/// which store it was.
fn assert_the_store_was_waited_out(logs: &LogCapture, unit: &str) {
    let cause = the_denial(logs, "store_timeout");
    assert_eq!(cause.level, "warn");
    assert_eq!(cause.field("unit").as_deref(), Some(unit));
    let chain = cause.field("error").unwrap_or_default();
    assert!(
        chain.contains("the throttler store `StalledStore` did not answer"),
        "the line names the store behind the trait object, got {:?}",
        cause.fields,
    );
    assert!(
        chain.contains(&format!("{} ms", HIT_TIMEOUT.as_millis())),
        "…and how long it was waited on, got {chain}",
    );
    assert_no_limit_was_exceeded(logs);
}

/// A store that could not count exceeded no limit: the cause line is the one
/// line, never followed by the over-limit one.
fn assert_no_limit_was_exceeded(logs: &LogCapture) {
    let exceeded = denials(logs, "limit_exceeded");
    assert!(exceeded.is_empty(), "{exceeded:#?}");
}

/// The window the stalled-store apps pin, and so the `Retry-After` a refusal for
/// a store that cannot answer carries.
const WINDOW_SECS: u64 = 60;

/// The HTTP edge the stalled-store apps mount, with its request timeout at the
/// default — the budget the guard's bound has to answer inside.
fn edge() -> HttpConfig {
    HttpConfig {
        port: 0,
        ..Default::default()
    }
}

/// Await `unit` on the paused clock for twice the bound and no longer, so a
/// guard that stopped bounding its store fails here rather than hang.
async fn within_twice_the_bound<T>(unit: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(HIT_TIMEOUT * 2, unit)
        .await
        .unwrap_or_else(|_| panic!("no answer within twice HIT_TIMEOUT ({HIT_TIMEOUT:?})"))
}

#[controller(path = "/stalled")]
#[use_guards(ThrottlerGuard)]
struct StalledController;

#[routes]
impl StalledController {
    #[get("/ping")]
    #[public]
    async fn ping(&self) -> &'static str {
        "pong"
    }
}

#[module(
    imports = [
        HttpModule::for_root(edge()),
        ThrottlerModule::for_root(ThrottlerConfig {
            limit: 60,
            window: Duration::from_secs(WINDOW_SECS),
        }),
        StalledStoreModule,
    ],
    providers = [StalledController],
)]
struct StalledHttpModule;

#[module(
    imports = [
        HttpModule::for_root(edge()),
        ThrottlerModule::for_root(ThrottlerConfig {
            limit: 60,
            window: Duration::from_secs(WINDOW_SECS),
        }),
        SlowStoreModule,
    ],
    providers = [StalledController],
)]
struct SlowHttpModule;

#[module(
    imports = [
        HttpModule::for_root(edge()),
        ThrottlerModule::for_root(ThrottlerConfig {
            limit: 60,
            window: Duration::from_secs(WINDOW_SECS),
        }),
        PanickingStoreModule,
    ],
    providers = [StalledController],
)]
struct PanickingHttpModule;

#[module(
    imports = [
        HttpModule::for_root(edge()),
        ThrottlerModule::for_root(ThrottlerConfig {
            limit: 60,
            window: Duration::from_secs(WINDOW_SECS),
        }),
        FailingStoreModule,
    ],
    providers = [StalledController],
)]
struct FailingHttpModule;

/// The line says which store failed, on which edge, and why, and holds no
/// part of the bucket's key — the caller's address is in it. The store itself
/// says nothing: the denial's line, at `warn`, is the one line.
fn assert_the_store_failure_was_said(logs: &LogCapture, unit: &str) {
    let said = the_denial(logs, "store_failed");
    assert_eq!(said.level, "warn");
    assert_eq!(said.field("unit").as_deref(), Some(unit));
    assert!(
        said.field("error")
            .is_some_and(|error| error.contains("the throttler store `FailingStore` failed")),
        "the line names the store behind the trait object, got {:?}",
        said.fields,
    );
    assert!(
        said.field("error")
            .is_some_and(|error| error.contains(STORE_FAILURE)),
        "the line carries the store's own failure, got {:?}",
        said.fields,
    );
    assert!(
        said.field("key").is_none() && said.fields.values().all(|value| !value.contains('\u{1f}')),
        "the line holds no bucket key, got {:?}",
        said.fields,
    );
    assert_no_limit_was_exceeded(logs);
}

/// A store that says it could not count is refused for the window, fail
/// closed — the one answer the guard gives for a store's failure, whatever
/// the store would have chosen.
#[tokio::test]
async fn a_store_that_fails_is_refused_for_the_window_and_said_once() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<FailingHttpModule>()
        .await
        .expect("a custom store bound the documented way boots");

    let refused = app.http().get("/stalled/ping").send().await;

    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    refused.assert_header("retry-after", WINDOW_SECS.to_string());
    assert_the_store_failure_was_said(&logs, "http.request");
}

/// The line a store that unwound is filed under: the guard's, at `error`.
const PANICKED: &str = "throttler store panicked; denying (fail-closed)";

/// A store that unwinds is a store that could not count: the caller is refused
/// for the window, as past the bound, where it used to be dropped unanswered.
#[tokio::test]
async fn a_store_that_panics_is_refused_for_the_window_and_said_once() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<PanickingHttpModule>()
        .await
        .expect("a custom store bound the documented way boots");

    let refused = app.http().get("/stalled/ping").send().await;

    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    refused.assert_header("retry-after", WINDOW_SECS.to_string());
    let said = logs.expect_one(nest_rs_throttler::TARGET, PANICKED);
    assert_eq!(said.level, "error");
    assert_eq!(said.field("transport").as_deref(), Some("http"));
    assert_eq!(
        said.field("store").as_deref(),
        Some("PanickingStore"),
        "the line names the store behind the trait object, got {:?}",
        said.fields,
    );
    assert_eq!(
        said.field(nest_rs_core::panic::FIELD).as_deref(),
        Some("the store's client unwound"),
    );
    assert_no_limit_was_exceeded(&logs);
}

#[tokio::test(start_paused = true)]
async fn a_store_that_never_answers_is_refused_at_the_bound_over_http() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<StalledHttpModule>()
        .await
        .expect("a custom store bound the documented way boots");

    let sent = tokio::time::Instant::now();
    let refused = within_twice_the_bound(app.http().get("/stalled/ping").send()).await;
    let waited = sent.elapsed();

    // A `503` here is the edge's request timeout answering first: the guard's
    // bound would be past it.
    refused.assert_status(StatusCode::TOO_MANY_REQUESTS);
    refused.assert_header("retry-after", WINDOW_SECS.to_string());
    assert!(
        waited >= HIT_TIMEOUT,
        "refused at the bound, not before: {waited:?}"
    );
    let timeout = edge()
        .request_timeout
        .expect("the HTTP edge bounds a request by default");
    assert!(
        waited < timeout,
        "…and before the edge's own request timeout: {waited:?}"
    );
    assert_the_store_was_waited_out(&logs, "http.request");
}

#[tokio::test(start_paused = true)]
async fn a_store_answering_inside_the_bound_is_waited_for() {
    let logs = LogCapture::install();
    let app = TestApp::for_module::<SlowHttpModule>()
        .await
        .expect("a custom store bound the documented way boots");

    within_twice_the_bound(app.http().get("/stalled/ping").send())
        .await
        .assert_status_is_ok();
    logs.expect_none(
        nest_rs_throttler::TARGET,
        "throttler store did not answer within the guard's timeout; denying (fail-closed)",
    );
}

#[test]
fn the_bound_answers_before_the_http_edge_times_a_request_out() {
    let timeout = HttpConfig::default()
        .request_timeout
        .expect("the HTTP edge bounds a request by default");
    assert!(HIT_TIMEOUT < timeout, "{HIT_TIMEOUT:?} vs {timeout:?}");
}

// Each module below binds the guard where a developer would — the only witness
// of its `GuardFor` declaration, since `#[operations]`, `#[tools]` and
// `#[messages]` bind every guard they name on their edge's view. A site pinning
// `#[meta(Throttle::per_minute(1))]` under a module default no test reaches has
// its metadata honoured when a second call is refused; one pinning none is read
// for the keys its store is handed.

/// A default no test reaches, so a refusal is the site's own budget.
fn generous() -> ThrottlerConfig {
    ThrottlerConfig {
        limit: 1_000,
        window: Duration::from_secs(60),
    }
}

mod graphql {
    use nest_rs_core::__private::{HandlerDeclaration, MetaLevels, declare_handler};
    use nest_rs_core::module;
    use nest_rs_core::{Handler, Posture, ServedAddress};
    use nest_rs_graphql::async_graphql::Result as GraphqlResult;
    use nest_rs_graphql::{GraphqlModule, operations, resolver};
    use nest_rs_testing::TestApp;
    use nest_rs_throttler::{Throttle, ThrottlerGuard, ThrottlerModule};

    use super::{
        StalledStoreModule, assert_the_store_was_waited_out, edge, generous, within_twice_the_bound,
    };

    #[resolver]
    #[use_guards(ThrottlerGuard)]
    struct RatedResolver;

    #[operations]
    impl RatedResolver {
        #[query]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> GraphqlResult<String> {
            Ok("ok".to_owned())
        }

        #[query]
        #[public]
        async fn tock(&self) -> GraphqlResult<String> {
            Ok("ok".to_owned())
        }

        #[mutation]
        #[public]
        #[meta(Throttle::per_minute(1))]
        #[graphql(name = "tick")]
        async fn tick_once(&self) -> GraphqlResult<String> {
            Ok("ok".to_owned())
        }
    }

    #[derive(nest_rs_graphql::async_graphql::SimpleObject)]
    #[graphql(complex)]
    struct Clock {
        id: i32,
    }

    #[resolver]
    struct ClockResolver;

    #[operations]
    impl ClockResolver {
        #[query]
        #[public]
        async fn clock(&self) -> Clock {
            Clock { id: 1 }
        }

        /// A field named as the root `tick`, under the module default.
        #[field_resolver]
        #[use_guards(ThrottlerGuard)]
        async fn tick(&self, parent: &Clock) -> String {
            format!("ok-{}", parent.id)
        }
    }

    #[module(
        imports = [GraphqlModule, ThrottlerModule::for_root(generous())],
        providers = [RatedResolver, ClockResolver],
    )]
    struct NestedGraphqlModule;

    #[derive(nest_rs_graphql::async_graphql::SimpleObject)]
    #[graphql(complex)]
    struct Bell {
        id: i32,
    }

    /// The budget sits on the resolver: a `#[field_resolver]` takes no `#[meta]` of its own.
    #[resolver]
    #[meta(Throttle::per_minute(1))]
    struct BellResolver;

    #[operations]
    impl BellResolver {
        #[query]
        #[public]
        async fn bell(&self) -> Bell {
            Bell { id: 1 }
        }

        #[mutation]
        #[public]
        async fn ring_bell(&self) -> Bell {
            Bell { id: 1 }
        }

        #[field_resolver]
        #[use_guards(ThrottlerGuard)]
        async fn chime(&self, parent: &Bell) -> String {
            format!("chime-{}", parent.id)
        }
    }

    #[module(
        imports = [GraphqlModule, ThrottlerModule::for_root(generous())],
        providers = [BellResolver],
    )]
    struct BellGraphqlModule;

    /// A feature's resolver and an app's, which the naming law gives one ident, each
    /// serving `post` from a method of that name under another root.
    mod feature {
        use nest_rs_graphql::async_graphql::Result as GraphqlResult;
        use nest_rs_graphql::{operations, resolver};
        use nest_rs_throttler::{Throttle, ThrottlerGuard};

        #[resolver]
        #[use_guards(ThrottlerGuard)]
        pub(super) struct PostsResolver;

        #[operations]
        impl PostsResolver {
            #[query]
            #[public]
            #[meta(Throttle::per_minute(1))]
            async fn post(&self) -> GraphqlResult<String> {
                Ok("read".to_owned())
            }
        }
    }

    mod app {
        use nest_rs_graphql::async_graphql::Result as GraphqlResult;
        use nest_rs_graphql::{operations, resolver};
        use nest_rs_throttler::{Throttle, ThrottlerGuard};

        #[resolver]
        #[use_guards(ThrottlerGuard)]
        pub(super) struct PostsResolver;

        #[operations]
        impl PostsResolver {
            #[mutation]
            #[public]
            #[meta(Throttle::per_minute(1))]
            async fn post(&self) -> GraphqlResult<String> {
                Ok("written".to_owned())
            }
        }
    }

    #[module(
        imports = [GraphqlModule, ThrottlerModule::for_root(generous())],
        providers = [feature::PostsResolver, app::PostsResolver],
    )]
    struct NamesakeGraphqlModule;

    #[module(
        imports = [
            GraphqlModule,
            ThrottlerModule::for_root(generous()),
        ],
        providers = [RatedResolver],
    )]
    struct RatedGraphqlModule;

    #[module(
        imports = [
            nest_rs_http::HttpModule::for_root(edge()),
            GraphqlModule,
            ThrottlerModule::for_root(generous()),
            StalledStoreModule,
        ],
        providers = [RatedResolver],
    )]
    struct StalledGraphqlModule;

    async fn app() -> TestApp {
        TestApp::for_module::<RatedGraphqlModule>()
            .await
            .expect("a resolver binding ThrottlerGuard boots")
    }

    async fn query(app: &TestApp, field: &str) -> String {
        document(app, &format!("{{ {field} }}")).await
    }

    async fn document(app: &TestApp, document: &str) -> String {
        app.http()
            .post("/graphql")
            .body_json(&serde_json::json!({ "query": document }))
            .send()
            .await
            .0
            .into_body()
            .into_string()
            .await
            .expect("the endpoint answers with a body")
    }

    /// `RatedResolver::tick`, the query, as a developer declares it.
    static TICK: Handler = declare_handler::<RatedResolver>(HandlerDeclaration {
        unit: nest_rs_graphql::unit::FIELD,
        host_name: "RatedResolver",
        method: "tick",
        address: "tick",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    /// `RatedResolver::tick_once`, the mutation served as `tick` too.
    static TICK_ONCE: Handler = declare_handler::<RatedResolver>(HandlerDeclaration {
        unit: nest_rs_graphql::unit::FIELD,
        host_name: "RatedResolver",
        method: "tick_once",
        address: "tick",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    #[tokio::test]
    async fn a_root_field_s_key_is_its_resolver_method_s_served_as_that_field() {
        let (app, keys) = super::recorded::<RatedGraphqlModule>().await;

        let query = document(&app, "{ tick }").await;
        assert!(query.contains("\"tick\":\"ok\""), "{query}");
        let queried = keys.the_one();
        let mutation = document(&app, "mutation { tick }").await;
        assert!(mutation.contains("\"tick\":\"ok\""), "{mutation}");
        let mutated = keys.the_one();

        assert_ne!(queried, mutated, "two methods serving one field name");
        assert_eq!(
            queried,
            super::stated_key(&app, &keys, &TICK, ServedAddress::field("query", "tick")).await,
        );
        assert_eq!(
            mutated,
            super::stated_key(
                &app,
                &keys,
                &TICK_ONCE,
                ServedAddress::field("mutation", "tick")
            )
            .await,
        );
    }

    #[tokio::test]
    async fn a_second_operation_inside_the_field_s_window_is_refused() {
        let logs = nest_rs_testing::LogCapture::install();
        let app = app().await;

        let first = query(&app, "tick").await;
        assert!(
            first.contains("\"tick\":\"ok\""),
            "the field resolves inside the budget: {first}",
        );

        let second = query(&app, "tick").await;
        assert!(
            second.contains("Too Many Requests"),
            "the second operation inside the window is refused: {second}",
        );
        assert!(
            !second.contains("\"tick\":\"ok\""),
            "…and the resolver body never ran: {second}",
        );
        for _ in 0..3 {
            let other = query(&app, "tock").await;
            assert!(
                other.contains("\"tock\":\"ok\""),
                "a field pinning no budget counts under the module default: {other}",
            );
        }

        let event = super::the_denial(&logs, "limit_exceeded");
        assert_eq!(event.level, "warn");
        assert_eq!(
            event.field("unit").as_deref(),
            Some("graphql.field"),
            "two edges share the message, so the unit is a field an operator \
             filters on, got {:?}",
            event.fields,
        );
        assert_eq!(
            event.field("field").as_deref(),
            Some("tick"),
            "the bucket is the field's, so the field is what the line names, \
             got {:?}",
            event.fields,
        );
        assert!(
            event.field("retry_after_ms").is_some(),
            "the event carries the wait, got {:?}",
            event.fields,
        );

        // Only for an anonymous caller, which this fixture is.
        let degraded = logs.expect_one(
            nest_rs_throttler::TARGET,
            "rate-limit keying degraded to a shared bucket",
        );
        assert_eq!(degraded.level, "warn");
        assert_eq!(
            degraded.field("reason").as_deref(),
            Some("graphql_anonymous_operation_shares_a_bucket"),
        );
    }

    #[tokio::test]
    async fn a_query_and_a_mutation_of_one_name_keep_their_own_budgets() {
        let app = app().await;

        let query = document(&app, "{ tick }").await;
        assert!(query.contains("\"tick\":\"ok\""), "{query}");
        let mutation = document(&app, "mutation { tick }").await;
        assert!(
            mutation.contains("\"tick\":\"ok\""),
            "the mutation spends no query's budget: {mutation}",
        );
        let again = document(&app, "mutation { tick }").await;
        assert!(again.contains("Too Many Requests"), "{again}");
    }

    #[tokio::test]
    async fn two_resolvers_of_one_ident_keep_their_own_budgets() {
        let app = TestApp::for_module::<NamesakeGraphqlModule>()
            .await
            .expect("two resolvers of one ident boot");

        let query = document(&app, "{ post }").await;
        assert!(query.contains("\"post\":\"read\""), "{query}");
        let mutation = document(&app, "mutation { post }").await;
        assert!(
            mutation.contains("\"post\":\"written\""),
            "the app's resolver spends no feature's budget: {mutation}",
        );
        let again = document(&app, "mutation { post }").await;
        assert!(again.contains("Too Many Requests"), "{again}");
    }

    #[tokio::test]
    async fn a_field_resolver_spends_no_root_field_s_budget() {
        let app = TestApp::for_module::<NestedGraphqlModule>()
            .await
            .expect("a field resolver binding ThrottlerGuard boots");

        let nested = document(&app, "{ clock { tick } }").await;
        assert!(nested.contains("\"tick\":\"ok-1\""), "{nested}");
        let root = document(&app, "{ tick }").await;
        assert!(
            root.contains("\"tick\":\"ok\""),
            "the root field spends no field resolver's budget: {root}",
        );
    }

    #[tokio::test]
    async fn a_field_resolver_keeps_one_budget_under_every_operation_type() {
        let app = TestApp::for_module::<BellGraphqlModule>()
            .await
            .expect("a field resolver binding ThrottlerGuard boots");

        let query = document(&app, "{ bell { chime } }").await;
        assert!(query.contains("\"chime\":\"chime-1\""), "{query}");
        let mutation = document(&app, "mutation { ringBell { chime } }").await;
        assert!(
            mutation.contains("Too Many Requests"),
            "the mutation resolves the field under the query's spent budget: {mutation}",
        );
        assert!(!mutation.contains("\"chime\":\"chime-1\""), "{mutation}");
    }

    /// A query's, which the HTTP edge would otherwise have answered with a `503`;
    /// a subscription's fields have no such timeout at all.
    #[tokio::test(start_paused = true)]
    async fn a_store_that_never_answers_refuses_the_field_at_the_bound() {
        let logs = nest_rs_testing::LogCapture::install();
        let app = TestApp::for_module::<StalledGraphqlModule>()
            .await
            .expect("a resolver over a custom store boots");

        let refused = within_twice_the_bound(query(&app, "tick")).await;

        assert!(
            refused.contains("Too Many Requests"),
            "a store that cannot answer refuses the field: {refused}",
        );
        assert!(
            !refused.contains("\"tick\":\"ok\""),
            "…and the resolver body never ran: {refused}",
        );
        assert_the_store_was_waited_out(&logs, "graphql.field");
    }

    /// The two federation root fields under the app's pool: a field no resolver declares is a
    /// unit of its own, apart from the other, from a root field and from the request carrying it.
    mod federation {
        use nest_rs_core::module;
        use nest_rs_graphql::{GraphqlConfig, GraphqlModule, operations, resolver};
        use nest_rs_guards::GlobalGuards;
        use nest_rs_testing::TestApp;
        use nest_rs_throttler::{Throttle, ThrottlerConfig, ThrottlerGuard, ThrottlerModule};
        use serde_json::json;

        use crate::guard::{RecordedKeys, generous, recorded};

        #[derive(nest_rs_graphql::async_graphql::SimpleObject)]
        struct Widget {
            id: i32,
        }

        /// Its `#[entity]` pins a budget, where `Widget`'s pins none.
        #[derive(nest_rs_graphql::async_graphql::SimpleObject)]
        struct Gauge {
            id: i32,
        }

        #[resolver]
        struct WidgetsResolver;

        #[operations]
        impl WidgetsResolver {
            #[query]
            #[public]
            async fn widget(&self, id: i32) -> Widget {
                Widget { id }
            }

            #[entity]
            #[public]
            async fn find_widget_by_id(&self, id: i32) -> Widget {
                Widget { id }
            }

            #[entity]
            #[public]
            #[meta(Throttle::per_minute(1))]
            async fn find_gauge_by_id(&self, id: i32) -> Gauge {
                Gauge { id }
            }
        }

        /// The resolver of its `#[entity]` pins the budget.
        #[derive(nest_rs_graphql::async_graphql::SimpleObject)]
        struct Dial {
            id: i32,
        }

        #[resolver]
        #[meta(Throttle::per_minute(1))]
        struct DialsResolver;

        #[operations]
        impl DialsResolver {
            #[entity]
            #[public]
            async fn find_dial_by_id(&self, id: i32) -> Dial {
                Dial { id }
            }
        }

        #[module(
            imports = [
                GraphqlModule::for_root(GraphqlConfig {
                    federation: true,
                    federation_sdl: nest_rs_config::Surface::Open,
                    ..GraphqlConfig::default()
                }),
                ThrottlerModule::for_root(generous()),
            ],
            providers = [WidgetsResolver, DialsResolver],
        )]
        struct SubgraphModule;

        #[module(imports = [SubgraphModule], providers = [GlobalGuards<(ThrottlerGuard,)>])]
        struct ThrottledSubgraphApp;

        /// Its `#[entity]` declares what another layer reads.
        #[derive(nest_rs_graphql::async_graphql::SimpleObject)]
        struct Page {
            id: i32,
        }

        /// As `Page`, the guard bound on its `#[entity]` too.
        #[derive(nest_rs_graphql::async_graphql::SimpleObject)]
        struct Draft {
            id: i32,
        }

        #[resolver]
        struct PagesResolver;

        #[operations]
        impl PagesResolver {
            #[entity]
            #[public]
            #[meta("read by another layer")]
            async fn find_page_by_id(&self, id: i32) -> Page {
                Page { id }
            }

            #[entity]
            #[public]
            #[meta("read by another layer")]
            #[use_guards(ThrottlerGuard)]
            async fn find_draft_by_id(&self, id: i32) -> Draft {
                Draft { id }
            }
        }

        #[module(
            imports = [
                GraphqlModule::for_root(GraphqlConfig {
                    federation: true,
                    federation_sdl: nest_rs_config::Surface::Open,
                    ..GraphqlConfig::default()
                }),
                ThrottlerModule::for_root(ThrottlerConfig::default()),
            ],
            providers = [WidgetsResolver, PagesResolver, GlobalGuards<(ThrottlerGuard,)>],
        )]
        struct PagesApp;

        #[tokio::test]
        async fn a_pooled_guard_counts_an_entity_call_once_unless_a_limit_is_declared_or_bound_there()
         {
            let app = TestApp::for_module::<PagesApp>().await.expect("boots");
            let referenced = async |entity: &str| {
                let reps: Vec<_> = (0..70)
                    .map(|id| format!(r#"{{ __typename: "{entity}", id: {id} }}"#))
                    .collect();
                let (reps, selection) = (reps.join(", "), format!("... on {entity} {{ id }}"));
                super::document(
                    &app,
                    &format!("{{ _entities(representations: [{reps}]) {{ {selection} }} }}"),
                )
                .await
            };

            let pages = referenced("Page").await;
            assert!(pages.contains("\"id\":69"), "one call, under 60: {pages}");
            let drafts = referenced("Draft").await;
            assert!(drafts.contains("Too Many Requests"), "{drafts}");
        }

        const REFERENCE: &str =
            "query($reps: [_Any!]!) { _entities(representations: $reps) { ... on Widget { id } } }";

        /// What one POST of `body` answers, and the keys its guards counted: the request's, then
        /// its one field's.
        async fn posted(
            app: &TestApp,
            keys: &RecordedKeys,
            body: serde_json::Value,
        ) -> (String, [String; 2]) {
            let answer = app
                .http()
                .post("/graphql")
                .body_json(&body)
                .send()
                .await
                .0
                .into_body()
                .into_string()
                .await
                .expect("the endpoint answers with a body");
            let counted = <[String; 2]>::try_from(keys.taken())
                .unwrap_or_else(|keys| panic!("the request, then its one field: {keys:?}"));
            (answer, counted)
        }

        /// One `_entities` call, for the widget `id`.
        async fn referenced(app: &TestApp, keys: &RecordedKeys, id: i32) -> (String, [String; 2]) {
            let reps = json!([{ "__typename": "Widget", "id": id }]);
            posted(
                app,
                keys,
                json!({ "query": REFERENCE, "variables": { "reps": reps } }),
            )
            .await
        }

        #[tokio::test]
        async fn a_pooled_guard_holds_an_entity_to_the_budget_it_pins() {
            let app = TestApp::for_module::<ThrottledSubgraphApp>()
                .await
                .expect("a subgraph under a pooled ThrottlerGuard boots");
            let reference = async |entity: &str| {
                let representation = format!(r#"{{ __typename: "{entity}", id: 1 }}"#);
                let selection = format!("... on {entity} {{ id }}");
                super::document(
                    &app,
                    &format!(
                        "{{ _entities(representations: [{representation}]) {{ {selection} }} }}"
                    ),
                )
                .await
            };

            for _ in 0..2 {
                let widget = reference("Widget").await;
                assert!(widget.contains("\"id\":1"), "under the default: {widget}");
            }
            for entity in ["Gauge", "Dial"] {
                let first = reference(entity).await;
                assert!(first.contains("\"id\":1"), "{entity}: {first}");
                let again = reference(entity).await;
                assert!(again.contains("Too Many Requests"), "{entity}: {again}");
            }
        }

        #[tokio::test]
        async fn a_federation_field_is_a_bucket_of_its_own_whatever_references_it_is_asked() {
            let (app, keys) = recorded::<ThrottledSubgraphApp>().await;

            let (seven, [request, entities]) = referenced(&app, &keys, 7).await;
            assert!(seven.contains("\"id\":7"), "{seven}");
            let (eight, again) = referenced(&app, &keys, 8).await;
            assert!(eight.contains("\"id\":8"), "{eight}");
            assert_eq!(
                again,
                [request.clone(), entities.clone()],
                "one caller, one request and one `_entities` bucket, whatever the references",
            );

            let (sdl, [_, service]) =
                posted(&app, &keys, json!({ "query": "{ _service { sdl } }" })).await;
            assert!(sdl.contains("\"sdl\""), "{sdl}");
            let (widget, [_, root]) =
                posted(&app, &keys, json!({ "query": "{ widget(id: 1) { id } }" })).await;
            assert!(widget.contains("\"id\":1"), "{widget}");

            let units = [&request, &entities, &service, &root];
            for (index, unit) in units.iter().enumerate() {
                for other in &units[index + 1..] {
                    assert_ne!(unit, other, "{units:?}");
                }
            }
        }
    }
}

mod mcp {
    use nest_rs_core::__private::{HandlerDeclaration, MetaLevels, declare_handler};
    use nest_rs_core::module;
    use nest_rs_core::{Handler, Posture, ServedAddress};
    use nest_rs_mcp::{McpError, mcp, tools};
    use nest_rs_testing::TestApp;
    use nest_rs_testing::mcp::{call_method, call_tool, open_session, result};
    use nest_rs_throttler::{Throttle, ThrottlerGuard, ThrottlerModule};

    use super::{
        StalledStoreModule, assert_the_store_was_waited_out, edge, generous, within_twice_the_bound,
    };

    const PATH: &str = "/mcp/rated";

    #[mcp(path = "/mcp/rated")]
    #[use_guards(ThrottlerGuard)]
    #[derive(Clone, Default)]
    struct RatedTool;

    #[tools]
    impl RatedTool {
        /// Answer with a constant — the assertions are about what ran around it.
        #[tool]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> Result<String, McpError> {
            Ok("ok".to_owned())
        }

        /// The same, under the module default.
        #[tool]
        #[public]
        async fn tock(&self) -> Result<String, McpError> {
            Ok("ok".to_owned())
        }
    }

    #[mcp(path = "/mcp/rated")]
    #[use_guards(ThrottlerGuard)]
    #[derive(Clone, Default)]
    struct RatedPromptTool;

    #[tools]
    impl RatedPromptTool {
        /// A prompt named as the tool, at the same endpoint.
        #[prompt]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> Result<nest_rs_mcp::model::GetPromptResult, McpError> {
            Ok(nest_rs_mcp::model::GetPromptResult::new(vec![
                nest_rs_mcp::model::PromptMessage::new_text(nest_rs_mcp::model::Role::User, "hi"),
            ]))
        }
    }

    #[mcp(path = "/mcp/other")]
    #[use_guards(ThrottlerGuard)]
    #[derive(Clone, Default)]
    struct OtherTool;

    #[tools]
    impl OtherTool {
        /// A tool named as the other endpoint's.
        #[tool]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> Result<String, McpError> {
            Ok("ok".to_owned())
        }
    }

    const TEMPLATE: &str = "memo://{id}";

    #[mcp(path = "/mcp/rated")]
    #[use_guards(ThrottlerGuard)]
    #[derive(Clone, Default)]
    struct RatedResourceTool;

    #[tools]
    impl RatedResourceTool {
        /// One memo, by the id its URI carries.
        #[resource(template = "memo://{id}")]
        #[public]
        async fn memo(&self, id: u32) -> Result<String, McpError> {
            Ok(format!("memo {id}"))
        }

        /// Every memo a caller may read.
        #[resources]
        #[public]
        async fn memos(&self) -> Result<Vec<nest_rs_mcp::model::Resource>, McpError> {
            Ok(vec![nest_rs_mcp::model::Resource::new("memo://1", "first")])
        }
    }

    #[module(
        imports = [
            nest_rs_mcp::McpModule::for_root(nest_rs_mcp::McpAccess::Public),
            ThrottlerModule::for_root(generous()),
        ],
        providers = [RatedTool, RatedPromptTool, OtherTool],
    )]
    struct KindsMcpModule;

    #[module(
        imports = [
            nest_rs_mcp::McpModule::for_root(nest_rs_mcp::McpAccess::Public),
            ThrottlerModule::for_root(generous()),
        ],
        providers = [RatedResourceTool],
    )]
    struct ResourcesMcpModule;

    // With no guard at its request `/mcp` is deny-all, and a `401` would hide
    // whether the per-operation chain ran at all: the endpoint is opened.
    #[module(
        imports = [
            nest_rs_mcp::McpModule::for_root(nest_rs_mcp::McpAccess::Public),
            ThrottlerModule::for_root(generous()),
        ],
        providers = [RatedTool],
    )]
    struct RatedMcpModule;

    // `sse-stream` re-arms its keep-alive from the real clock, which a paused one
    // leaves behind at every jump.
    #[module(
        imports = [
            nest_rs_http::HttpModule::for_root(edge()),
            nest_rs_mcp::McpModule::for_root((
                nest_rs_mcp::McpAccess::Public,
                nest_rs_mcp::McpConfig {
                    sse_keep_alive: None,
                    ..Default::default()
                },
            )),
            ThrottlerModule::for_root(generous()),
            StalledStoreModule,
        ],
        providers = [RatedTool],
    )]
    struct StalledMcpModule;

    /// `RatedTool::tick`, as a developer declares it.
    static TOOL: Handler = declare_handler::<RatedTool>(HandlerDeclaration {
        unit: nest_rs_mcp::unit::OPERATION,
        host_name: "RatedTool",
        method: "tick",
        address: "tick",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    /// `RatedPromptTool::tick`, the prompt named as the tool.
    static PROMPT: Handler = declare_handler::<RatedPromptTool>(HandlerDeclaration {
        unit: nest_rs_mcp::unit::OPERATION,
        host_name: "RatedPromptTool",
        method: "tick",
        address: "tick",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    /// `RatedResourceTool::memo`, the read, addressed by its template.
    static MEMO: Handler = declare_handler::<RatedResourceTool>(HandlerDeclaration {
        unit: nest_rs_mcp::unit::OPERATION,
        host_name: "RatedResourceTool",
        method: "memo",
        address: TEMPLATE,
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    /// `RatedResourceTool::memos`, the listing, addressed by its method.
    static MEMOS: Handler = declare_handler::<RatedResourceTool>(HandlerDeclaration {
        unit: nest_rs_mcp::unit::OPERATION,
        host_name: "RatedResourceTool",
        method: "memos",
        address: "memos",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    /// What the endpoint answers `method` with `params`, on `session`.
    async fn asked(
        app: &TestApp,
        session: &str,
        method: &str,
        params: serde_json::Value,
    ) -> serde_json::Value {
        result(&call_method(app.http(), PATH, session, None, method, params).await)
    }

    #[tokio::test]
    async fn a_tool_s_and_a_prompt_s_keys_are_their_host_method_s_at_the_endpoint_s_path() {
        let (app, keys) = super::recorded::<KindsMcpModule>().await;

        let tool = call_tool(app.http(), PATH, "tick", None).await;
        assert!(tool.contains("ok"), "{tool}");
        let called = keys.the_one();
        let session = open_session(app.http(), PATH, None).await;
        call_method(
            app.http(),
            PATH,
            &session,
            None,
            "prompts/get",
            serde_json::json!({ "name": "tick", "arguments": {} }),
        )
        .await;
        let fetched = keys.the_one();

        assert_ne!(called, fetched, "a tool and a prompt of one name");
        assert_eq!(
            called,
            super::stated_key(&app, &keys, &TOOL, ServedAddress::tool("tick").at(PATH)).await,
        );
        assert_eq!(
            fetched,
            super::stated_key(&app, &keys, &PROMPT, ServedAddress::prompt("tick").at(PATH)).await,
        );
    }

    #[tokio::test]
    async fn a_resource_s_key_is_its_template_s_whatever_uri_reads_it_and_a_listing_s_is_its_method_s()
     {
        let (app, keys) = super::recorded::<ResourcesMcpModule>().await;
        let session = open_session(app.http(), PATH, None).await;
        let read = |uri: &'static str| serde_json::json!({ "uri": uri });

        let one = asked(&app, &session, "resources/read", read("memo://1")).await;
        assert_eq!(one["result"]["contents"][0]["text"], "memo 1", "{one}");
        let read_key = keys.the_one();
        let two = asked(&app, &session, "resources/read", read("memo://2")).await;
        assert_eq!(two["result"]["contents"][0]["text"], "memo 2", "{two}");
        assert_eq!(
            keys.the_one(),
            read_key,
            "one template, one bucket, whatever id its URI carries",
        );

        for uri in ["other://1", "memo://x"] {
            let unread = asked(&app, &session, "resources/read", read(uri)).await;
            assert_eq!(
                keys.taken(),
                Vec::<String>::new(),
                "{uri}: a URI no template reads, of another scheme or in the template's own shape \
                 with an id that is no `u32`, is counted in no bucket",
            );
            assert!(unread["error"].is_object(), "{uri}: {unread}");
        }

        let listing = asked(&app, &session, "resources/list", serde_json::json!({})).await;
        assert_eq!(
            listing["result"]["resources"][0]["uri"], "memo://1",
            "{listing}"
        );
        let listed_key = keys.the_one();

        assert_ne!(read_key, listed_key, "a read and the listing");
        assert_eq!(
            read_key,
            super::stated_key(
                &app,
                &keys,
                &MEMO,
                ServedAddress::resource(TEMPLATE).at(PATH)
            )
            .await,
        );
        assert_eq!(
            listed_key,
            super::stated_key(
                &app,
                &keys,
                &MEMOS,
                ServedAddress::resource("memos").at(PATH)
            )
            .await,
        );
    }

    #[tokio::test]
    async fn a_second_tool_call_inside_the_tool_s_window_is_refused() {
        let logs = nest_rs_testing::LogCapture::install();
        let app = TestApp::for_module::<RatedMcpModule>()
            .await
            .expect("an #[mcp] host binding ThrottlerGuard boots");

        let first = call_tool(app.http(), PATH, "tick", None).await;
        assert!(
            first.contains("ok"),
            "the tool runs inside the budget: {first}"
        );

        let second = call_tool(app.http(), PATH, "tick", None).await;
        assert!(
            second.contains("Too Many Requests"),
            "the second call inside the window is refused: {second}",
        );
        for _ in 0..3 {
            let other = call_tool(app.http(), PATH, "tock", None).await;
            assert!(
                !other.contains("Too Many Requests"),
                "a tool pinning no budget counts under the module default: {other}",
            );
        }

        let event = super::the_denial(&logs, "limit_exceeded");
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("unit").as_deref(), Some("mcp.operation"));
        assert_eq!(
            event.field("tool").as_deref(),
            Some("tick"),
            "the bucket is the operation's, got {:?}",
            event.fields,
        );
        assert!(event.field("retry_after_ms").is_some());

        let degraded = logs.expect_one(
            nest_rs_throttler::TARGET,
            "rate-limit keying degraded to a shared bucket",
        );
        assert_eq!(degraded.level, "warn");
        assert_eq!(
            degraded.field("reason").as_deref(),
            Some("mcp_anonymous_operation_shares_a_bucket"),
        );
    }

    #[tokio::test]
    async fn a_tool_a_prompt_and_another_endpoint_s_tool_of_one_name_keep_their_own_budgets() {
        let app = TestApp::for_module::<KindsMcpModule>()
            .await
            .expect("two #[mcp] endpoints binding ThrottlerGuard boot");

        let tool = call_tool(app.http(), PATH, "tick", None).await;
        assert!(tool.contains("ok"), "{tool}");
        let session = open_session(app.http(), PATH, None).await;
        let prompt = call_method(
            app.http(),
            PATH,
            &session,
            None,
            "prompts/get",
            serde_json::json!({ "name": "tick", "arguments": {} }),
        )
        .await;
        assert!(
            !prompt.contains("Too Many Requests"),
            "a prompt spends no tool's budget: {prompt}",
        );
        let other = call_tool(app.http(), "/mcp/other", "tick", None).await;
        assert!(
            !other.contains("Too Many Requests"),
            "another endpoint's tool spends none either: {other}",
        );
        let again = call_tool(app.http(), PATH, "tick", None).await;
        assert!(again.contains("Too Many Requests"), "{again}");
    }

    /// The call answers over a stream, after the handler the HTTP request timeout
    /// covers has returned: the guard's bound is the only one the operation has.
    #[tokio::test(start_paused = true)]
    async fn a_store_that_never_answers_refuses_the_tool_call_at_the_bound() {
        let logs = nest_rs_testing::LogCapture::install();
        let app = TestApp::for_module::<StalledMcpModule>()
            .await
            .expect("an #[mcp] host over a custom store boots");

        let refused = within_twice_the_bound(call_tool(app.http(), PATH, "tick", None)).await;

        assert!(
            refused.contains("Too Many Requests"),
            "a store that cannot answer refuses the call: {refused}",
        );
        assert_the_store_was_waited_out(&logs, "mcp.operation");
    }
}

mod ws {

    use nest_rs_core::__private::{
        HandlerDeclaration, MetaLevels, declare_handler, new_unit_context,
    };
    use nest_rs_core::{
        Handler, Layer, Peer, Posture, UnitContext, UnitView, async_trait, injectable, module,
    };
    use nest_rs_guards::__private::Refused;
    use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor};
    use nest_rs_http::HttpView;
    use nest_rs_testing::TestApp;
    use nest_rs_throttler::{Throttle, ThrottlerGuard, ThrottlerModule};
    use nest_rs_ws::{WsModule, gateway, messages};

    use super::{
        FailingStoreModule, StalledStoreModule, assert_the_store_failure_was_said,
        assert_the_store_was_waited_out, generous, within_twice_the_bound,
    };

    #[gateway(path = "/ws/rated")]
    struct RatedGateway;

    #[messages]
    impl RatedGateway {
        #[subscribe_message("tick")]
        #[use_guards(ThrottlerGuard)]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> &'static str {
            "ok"
        }

        #[subscribe_message("tock")]
        #[use_guards(ThrottlerGuard)]
        #[public]
        async fn tock(&self) -> &'static str {
            "ok"
        }
    }

    #[module(
        imports = [WsModule, ThrottlerModule::for_root(generous())],
        providers = [RatedGateway],
    )]
    struct RatedWsModule;

    /// A gateway of its own registry, whose connections it numbers from `0`.
    #[gateway(path = "/ws/other")]
    struct OtherGateway;

    #[messages]
    impl OtherGateway {
        #[subscribe_message("tick")]
        #[use_guards(ThrottlerGuard)]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> &'static str {
            "ok"
        }
    }

    #[module(
        imports = [WsModule, ThrottlerModule::for_root(generous())],
        providers = [RatedGateway, OtherGateway],
    )]
    struct TwoGatewaysModule;

    /// A limit on the gateway, `tick` pinning a narrower one.
    #[gateway(path = "/ws/rated-whole")]
    #[use_guards(ThrottlerGuard)]
    #[meta(Throttle::per_minute(2))]
    struct WholeGateway;

    #[messages]
    impl WholeGateway {
        #[subscribe_message("tick")]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> &'static str {
            "ok"
        }

        #[subscribe_message("tock")]
        #[public]
        async fn tock(&self) -> &'static str {
            "ok"
        }
    }

    #[module(
        imports = [WsModule, ThrottlerModule::for_root(generous())],
        providers = [WholeGateway],
    )]
    struct WholeGatewayModule;

    /// Admits a connection, deciding no message.
    #[injectable]
    #[derive(Default, Layer)]
    struct ApiKeyGuard;

    #[async_trait]
    impl Guard for ApiKeyGuard {
        async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            Ok(())
        }
    }

    impl GuardFor<HttpView> for ApiKeyGuard {}

    #[gateway(path = "/ws/keyed")]
    #[use_guards(ApiKeyGuard)]
    struct KeyedGateway;

    #[messages]
    impl KeyedGateway {
        #[subscribe_message("tick")]
        #[public]
        #[meta(Throttle::per_minute(1))]
        async fn tick(&self) -> &'static str {
            "ok"
        }
    }

    #[module(
        imports = [WsModule, ThrottlerModule::for_root(generous())],
        providers = [ApiKeyGuard, KeyedGateway, GlobalGuards<(ThrottlerGuard,)>],
    )]
    struct KeyedApp;

    #[module(
        imports = [
            WsModule,
            ThrottlerModule::for_root(generous()),
            StalledStoreModule,
        ],
        providers = [RatedGateway],
    )]
    struct StalledWsModule;

    #[module(
        imports = [
            WsModule,
            ThrottlerModule::for_root(generous()),
            FailingStoreModule,
        ],
        providers = [RatedGateway],
    )]
    struct FailingWsModule;

    #[tokio::test]
    async fn a_second_message_on_one_connection_inside_the_event_s_window_is_refused() {
        let logs = nest_rs_testing::LogCapture::install();
        let app = TestApp::builder()
            .module::<RatedWsModule>()
            .build_ws()
            .await
            .expect("a #[subscribe_message] binding ThrottlerGuard boots on a real port");
        let mut socket = app.socket("/ws/rated").connect().await;

        socket.send("tick", serde_json::Value::Null).await;
        let first = socket.next_envelope().await;
        assert_eq!(first["data"], "ok", "inside the budget: {first}");

        socket.send("tick", serde_json::Value::Null).await;
        let refused = socket.next_envelope().await;
        assert_eq!(
            refused["event"], "tick",
            "the refusal answers its event: {refused}"
        );
        assert_eq!(refused["data"]["error"], "Too Many Requests", "{refused}");
        assert_eq!(refused["data"]["code"], "RATE_LIMITED", "{refused}");

        for _ in 0..3 {
            socket.send("tock", serde_json::Value::Null).await;
            let other = socket.next_envelope().await;
            assert_eq!(
                other["data"], "ok",
                "an event pinning no budget counts under the module default: {other}",
            );
        }

        let event = super::the_denial(&logs, "limit_exceeded");
        assert_eq!(event.level, "warn");
        assert_eq!(event.field("unit").as_deref(), Some("ws.message"));
        assert_eq!(
            event.field("event").as_deref(),
            Some("tick"),
            "the event names the unit, got {:?}",
            event.fields,
        );
        assert!(
            event
                .field("conn_id")
                .is_some_and(|connection| connection.parse::<u64>().is_ok()),
            "…and the connection the bucket is keyed on, a number this process \
             minted for the socket — never the peer's address, got {:?}",
            event.fields,
        );
        assert_eq!(event.field("client"), None, "got {:?}", event.fields);
        assert!(event.field("retry_after_ms").is_some());

        app.shutdown().await.expect("the transport stops cleanly");
    }

    #[tokio::test]
    async fn one_event_on_two_gateways_is_two_budgets() {
        let app = TestApp::builder()
            .module::<TwoGatewaysModule>()
            .build_ws()
            .await
            .expect("two gateways binding ThrottlerGuard boot on a real port");
        let mut rated = app.socket("/ws/rated").connect().await;
        let mut other = app.socket("/ws/other").connect().await;

        rated.send("tick", serde_json::Value::Null).await;
        let first = rated.next_envelope().await;
        assert_eq!(first["data"], "ok", "{first}");
        other.send("tick", serde_json::Value::Null).await;
        let elsewhere = other.next_envelope().await;
        assert_eq!(
            elsewhere["data"], "ok",
            "the other gateway's first connection spends none of the first's budget: {elsewhere}",
        );
        other.send("tick", serde_json::Value::Null).await;
        let refused = other.next_envelope().await;
        assert_eq!(refused["data"]["error"], "Too Many Requests", "{refused}");

        app.shutdown().await.expect("the transport stops cleanly");
    }

    #[tokio::test]
    async fn a_pooled_guard_reads_the_limit_beside_a_message_whatever_its_gateway_binds() {
        let app = TestApp::builder()
            .module::<KeyedApp>()
            .build_ws()
            .await
            .expect("the pool reads the message's limit, so nothing is left unread");
        let mut socket = app.socket("/ws/keyed").connect().await;
        for answer in ["ok", "RATE_LIMITED"] {
            socket.send("tick", serde_json::Value::Null).await;
            let frame = socket.next_envelope().await;
            let data = &frame["data"];
            assert_eq!(data.get("code").unwrap_or(data), answer, "{frame}");
        }

        app.shutdown().await.expect("the transport stops cleanly");
    }

    #[tokio::test]
    async fn a_limit_on_the_gateway_counts_its_connections_then_each_event_on_each() {
        let app = TestApp::builder()
            .module::<WholeGatewayModule>()
            .build_ws()
            .await
            .expect("a gateway binding ThrottlerGuard boots on a real port");

        for _ in 0..2 {
            let mut socket = app.socket("/ws/rated-whole").connect().await;
            for (event, answer) in [
                ("tick", "ok"),
                ("tick", "RATE_LIMITED"),
                ("tock", "ok"),
                ("tock", "ok"),
                ("tock", "RATE_LIMITED"),
            ] {
                socket.send(event, serde_json::Value::Null).await;
                let frame = socket.next_envelope().await;
                let data = &frame["data"];
                assert_eq!(data.get("code").unwrap_or(data), answer, "{event}: {frame}");
            }
        }
        assert_eq!(
            app.socket("/ws/rated-whole").expect_refused().await,
            nest_rs_http::StatusCode::TOO_MANY_REQUESTS,
            "the client's third connection inside the gateway's window",
        );

        app.shutdown().await.expect("the transport stops cleanly");
    }

    struct Gateway;

    /// A message of the `tick` event, as `#[messages]` declares it.
    static TICK: Handler = declare_handler::<Gateway>(HandlerDeclaration {
        unit: nest_rs_ws::unit::MESSAGE,
        host_name: "Gateway",
        method: "tick",
        address: "tick",
        posture: Posture::Public,
        meta: MetaLevels::default,
    });

    struct Message;

    impl UnitView for Message {}

    /// The guard's entry on one message of connection `7`, its refusal filed,
    /// as the gateway's per-message table runs it: no socket, so time can be
    /// paused.
    async fn check_a_message(guard: &ThrottlerGuard) -> Result<(), Denial> {
        let mut view = Message;
        let mut cx = new_unit_context(&TICK, &mut view, Some(Peer::new(None, Some(7))), None);
        match guard.check(&mut cx).await {
            Ok(()) => Ok(()),
            Err(denial) => Err(Refused::by("ThrottlerGuard", guard, denial)
                .into_denial("guard denied the message", &cx)),
        }
    }

    /// No request timeout reaches a socket's messages at all.
    #[tokio::test(start_paused = true)]
    async fn a_store_that_never_answers_refuses_the_message_at_the_bound() {
        let logs = nest_rs_testing::LogCapture::install();
        let app = TestApp::for_module::<StalledWsModule>()
            .await
            .expect("a #[subscribe_message] over a custom store boots");
        let guard = app
            .container()
            .get::<ThrottlerGuard>()
            .expect("ThrottlerModule registers the guard as global infrastructure");

        let sent = tokio::time::Instant::now();
        let refused = within_twice_the_bound(check_a_message(&guard))
            .await
            .expect_err("a store that cannot answer refuses the message");

        assert!(sent.elapsed() >= nest_rs_throttler::HIT_TIMEOUT);
        assert_eq!(
            refused.http_status(),
            429,
            "refused as a rate limit, the one refusal a store that cannot answer gives",
        );
        assert_the_store_was_waited_out(&logs, "ws.message");
    }

    /// A store that says it could not count refuses the message as a rate
    /// limit, the refusal the edge frames for its client.
    #[tokio::test]
    async fn a_store_that_fails_refuses_the_message() {
        let logs = nest_rs_testing::LogCapture::install();
        let app = TestApp::for_module::<FailingWsModule>()
            .await
            .expect("a #[subscribe_message] over a custom store boots");
        let guard = app
            .container()
            .get::<ThrottlerGuard>()
            .expect("ThrottlerModule registers the guard as global infrastructure");

        let refused = check_a_message(&guard)
            .await
            .expect_err("a store that cannot count refuses the message");

        assert_eq!(refused.http_status(), 429);
        assert_the_store_failure_was_said(&logs, "ws.message");
    }

    /// One gateway answering each connection its number, over the store every boot shares: the two
    /// parts of a connection's bucket, read at the booted seam. Three boots each number their
    /// connections from 0, so only the guard's boot id tells their first connections apart; within
    /// one boot, only that number tells two connections apart, open together or one after the
    /// other's close.
    mod replicas {
        use std::sync::Arc;

        use nest_rs_core::__private::{HandlerDeclaration, MetaLevels, declare_handler};
        use nest_rs_core::{Handler, Peer, Posture, ServedAddress, module};
        use nest_rs_testing::TestApp;
        use nest_rs_testing::ws::{WsApp, WsSocket};
        use nest_rs_throttler::{ThrottlerGuard, ThrottlerModule, ThrottlerStore};
        use nest_rs_ws::{CloseCode, WsClient, WsModule, WsServer, gateway, messages};
        use serde_json::Value;

        use crate::guard::{RecordedKeys, stated_key_from};

        const PATH: &str = "/ws/replicated";

        #[gateway(path = "/ws/replicated")]
        struct ReplicatedGateway;

        #[messages]
        impl ReplicatedGateway {
            /// Answers the number its instance gave the connection.
            #[subscribe_message("tick")]
            #[use_guards(ThrottlerGuard)]
            #[public]
            async fn tick(&self, client: &WsClient<Self>) -> String {
                client.id().to_string()
            }
        }

        #[module(imports = [WsModule, ThrottlerModule], providers = [ReplicatedGateway])]
        struct ReplicaModule;

        /// `ReplicatedGateway::tick`, as a developer declares it.
        static TICK: Handler = declare_handler::<ReplicatedGateway>(HandlerDeclaration {
            unit: nest_rs_ws::unit::MESSAGE,
            host_name: "ReplicatedGateway",
            method: "tick",
            address: "tick",
            posture: Posture::Public,
            meta: MetaLevels::default,
        });

        /// One instance, counting in the store every instance shares.
        async fn instance(keys: &Arc<RecordedKeys>) -> WsApp {
            TestApp::builder()
                .module::<ReplicaModule>()
                .override_dyn::<dyn ThrottlerStore>(keys.clone())
                .build_ws()
                .await
                .expect("an instance boots over the store every instance shares")
        }

        /// The number `socket`'s instance gave its connection, as its `tick` answers it, and
        /// the key that message was counted under.
        async fn ticked(socket: &mut WsSocket, keys: &RecordedKeys) -> (u64, String) {
            socket.send("tick", Value::Null).await;
            let reply = socket.next_envelope().await;
            let number: u64 = reply["data"]
                .as_str()
                .and_then(|number| number.parse().ok())
                .unwrap_or_else(|| panic!("the recording store admits every message: {reply}"));
            (number, keys.the_one())
        }

        /// The key `instance`'s own guard builds for `tick` declared by hand, on its
        /// connection `number`.
        async fn stated(instance: &WsApp, keys: &RecordedKeys, number: u64) -> String {
            stated_key_from(
                instance.container(),
                keys,
                &TICK,
                ServedAddress::event("tick").at(PATH),
                Some(Peer::new(None, Some(number))),
            )
            .await
        }

        /// What `instance` numbers its first connection, and the one key that connection's `tick`s
        /// are counted under: the key its own guard builds for the message declared by hand.
        async fn first_connection(instance: &WsApp, keys: &RecordedKeys) -> (u64, String) {
            let mut socket = instance.socket(PATH).connect().await;
            let (number, key) = ticked(&mut socket, keys).await;
            assert_eq!(
                ticked(&mut socket, keys).await,
                (number, key.clone()),
                "one connection, one number and one bucket",
            );
            assert_eq!(
                key,
                stated(instance, keys, number).await,
                "`tick` at the gateway's path, on that connection of this boot",
            );
            (number, key)
        }

        #[tokio::test]
        async fn a_connection_s_bucket_is_its_own_on_each_instance_sharing_the_store_and_after_a_restart()
         {
            let keys = Arc::new(RecordedKeys::default());
            let (first, second) = (instance(&keys).await, instance(&keys).await);

            let on_first = first_connection(&first, &keys).await;
            let on_second = first_connection(&second, &keys).await;
            first.close().await;
            let restarted = instance(&keys).await;
            let on_restarted = first_connection(&restarted, &keys).await;

            assert_eq!(
                [on_second.0, on_restarted.0],
                [on_first.0; 2],
                "each instance numbers its first connection alike",
            );
            assert_ne!(
                on_first.1, on_second.1,
                "two instances counting in one store"
            );
            assert_ne!(
                on_first.1, on_restarted.1,
                "a restarted instance inherits no bucket"
            );
            assert_ne!(
                on_second.1, on_restarted.1,
                "nor a bucket of the instance still up"
            );

            second.close().await;
            restarted.close().await;
        }

        #[tokio::test]
        async fn two_connections_open_together_on_one_instance_each_count_under_their_own_number() {
            let keys = Arc::new(RecordedKeys::default());
            let app = instance(&keys).await;
            let mut first = app.socket(PATH).connect().await;
            let (first_number, first_key) = ticked(&mut first, &keys).await;
            let mut second = app.socket(PATH).connect().await;
            let (second_number, second_key) = ticked(&mut second, &keys).await;

            assert_ne!(
                first_number, second_number,
                "two connections open together are numbered apart",
            );
            assert_ne!(first_key, second_key, "and counted apart");
            assert_eq!(
                first_key,
                stated(&app, &keys, first_number).await,
                "the first, under its own number",
            );
            assert_eq!(
                second_key,
                stated(&app, &keys, second_number).await,
                "the second, under its own number",
            );
            assert_eq!(
                ticked(&mut first, &keys).await,
                (first_number, first_key),
                "the first connection keeps its number and its bucket once a second is open",
            );

            drop((first, second));
            app.close().await;
        }

        #[tokio::test]
        async fn a_connection_opened_after_another_closed_on_one_instance_is_numbered_and_counted_apart()
         {
            let keys = Arc::new(RecordedKeys::default());
            let app = instance(&keys).await;
            let mut closed = app.socket(PATH).connect().await;
            let (closed_number, closed_key) = ticked(&mut closed, &keys).await;
            closed
                .close(CloseCode::Normal, "done")
                .await
                .expect("RFC 6455 §5.5.1: a received Close is answered with one");
            // `RegistryGuard`'s `Drop` runs before the echo reaches the wire.
            assert_eq!(
                app.container()
                    .get::<WsServer<ReplicatedGateway>>()
                    .expect("WsModule provides the registry")
                    .connection_count(),
                0,
                "the instance let the closed connection go before the next one opens",
            );

            let mut newcomer = app.socket(PATH).connect().await;
            let (newcomer_number, newcomer_key) = ticked(&mut newcomer, &keys).await;

            assert_ne!(
                closed_number, newcomer_number,
                "a closed connection's number is not handed out again",
            );
            assert_ne!(
                closed_key, newcomer_key,
                "so the newcomer inherits no bucket"
            );

            drop((closed, newcomer));
            app.close().await;
        }
    }
}

/// A self-mount the pool gates at its edge, keyed like a route: on the template
/// its registration declared, never on the path a caller addressed.
mod self_mount {
    use nest_rs_core::__private::{HandlerDeclaration, MetaLevels, declare_handler};
    use nest_rs_core::{ContainerBuilder, Discoverable, Handler, Posture, module};

    use nest_rs_core::{Layer, UnitContext, async_trait, injectable};
    use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase};
    use nest_rs_http::StatusCode;
    use nest_rs_http::{HttpEndpointMeta, HttpView, Method, Response, endpoint_fn};
    use nest_rs_testing::{LogCapture, TestApp};
    use nest_rs_throttler::{ThrottlerConfig, ThrottlerGuard, ThrottlerModule};

    /// What covers a gated mount, which a rate limit alone does not.
    #[injectable]
    #[derive(Default, Layer)]
    struct Identified;

    #[async_trait]
    impl Guard for Identified {
        fn phase(&self) -> GuardPhase {
            GuardPhase::Authentication
        }

        async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
            Ok(())
        }
    }

    impl GuardFor<HttpView> for Identified {}

    struct Files;

    static FILES: Handler = declare_handler::<Files>(HandlerDeclaration {
        unit: nest_rs_http::unit::REQUEST,
        host_name: "Files",
        method: "",
        address: "/files",
        posture: Posture::Gated,
        meta: MetaLevels::default,
    });

    impl Discoverable for Files {
        fn register(builder: ContainerBuilder) -> ContainerBuilder {
            builder.attach_meta::<Self, HttpEndpointMeta>(
                HttpEndpointMeta::new(&FILES, "/files", "files", |_c, routes| {
                    routes.route(
                        Method::GET,
                        "/files/{*name}",
                        endpoint_fn(|_| async { Ok(Response::builder().body("file")) }),
                    );
                    routes.route(
                        Method::POST,
                        "/files/{*name}",
                        endpoint_fn(|_| async { Ok(Response::builder().body("file")) }),
                    );
                })
                .owned_by("Files"),
            )
        }
    }

    #[module(
        imports = [
            ThrottlerModule::for_root(ThrottlerConfig {
                limit: 2,
                window: std::time::Duration::from_secs(60),
                }),
        ],
        providers = [Identified, Files],
    )]
    struct FilesModule;

    #[module(
        imports = [FilesModule],
        providers = [nest_rs_guards::GlobalGuards<(Identified, ThrottlerGuard)>],
    )]
    struct TheThrottlerBucketsASelfMountByItsTemplateApp;

    #[tokio::test]
    async fn the_throttler_buckets_a_self_mount_by_its_template() {
        let logs = LogCapture::install();
        let app = TestApp::builder()
            .module::<TheThrottlerBucketsASelfMountByItsTemplateApp>()
            .build()
            .await
            .expect("boots");

        for file in ["/files/a.txt", "/files/b.txt"] {
            app.http().get(file).send().await.assert_status_is_ok();
        }
        app.http()
            .get("/files/c.txt")
            .send()
            .await
            .assert_status(StatusCode::TOO_MANY_REQUESTS);

        let event = super::the_denial(&logs, "limit_exceeded");
        assert_eq!(
            event.field("path").as_deref(),
            Some("/files/{*name}"),
            "the template it matched: {:?}",
            event.fields,
        );
        let mounted = logs.expect_one("nest_rs::routes", "mounted endpoint");
        for join in ["host", "path"] {
            assert_eq!(event.field(join), mounted.field(join), "{join}");
        }
    }

    #[tokio::test]
    async fn a_self_mount_s_methods_share_its_template_s_bucket() {
        let app = TestApp::builder()
            .module::<TheThrottlerBucketsASelfMountByItsTemplateApp>()
            .build()
            .await
            .expect("boots");

        app.http()
            .get("/files/a.txt")
            .send()
            .await
            .assert_status_is_ok();
        app.http()
            .post("/files/b.txt")
            .send()
            .await
            .assert_status_is_ok();
        app.http()
            .get("/files/c.txt")
            .send()
            .await
            .assert_status(StatusCode::TOO_MANY_REQUESTS);
    }
}

/// A controller's hand-registered entries, keyed as routes: one answering every method on its
/// template alone, one per method on its verb too.
mod hand_route {
    use std::sync::Mutex;

    use nest_rs_core::__private::{HandlerDeclaration, MetaLevels, declare_handler};
    use nest_rs_core::{ContainerBuilder, Discoverable, module};
    use nest_rs_core::{Handler, Posture, ServedAddress};
    use nest_rs_guards::Guard;
    use nest_rs_http::__private::check_request;
    use nest_rs_http::StatusCode;
    use nest_rs_http::{HttpRoutes, Request};
    use nest_rs_http::{Method, Response, endpoint_fn};
    use nest_rs_testing::TestApp;
    use nest_rs_throttler::{ThrottlerConfig, ThrottlerGuard, ThrottlerModule};

    struct Hooks;

    impl Discoverable for Hooks {
        fn register(builder: ContainerBuilder) -> ContainerBuilder {
            let meta = nest_rs_http::__private::http_controller_meta(
                "Hooks",
                "hooks",
                "/hooks",
                &[],
                Vec::new(),
                |_, routes| {
                    let hook = || endpoint_fn(|_| async { Ok(Response::builder().body("hook")) });
                    routes.route_any("/hooks/{*rest}", hook());
                    routes.route(Method::GET, "/hooks", hook());
                    routes.route(Method::POST, "/hooks", hook());
                },
            );
            builder
                .provide(Hooks)
                .attach_meta::<Hooks, nest_rs_http::HttpControllerMeta>(meta)
        }
    }

    #[module(
        imports = [
            ThrottlerModule::for_root(ThrottlerConfig {
                limit: 1,
                window: std::time::Duration::from_secs(60),
                }),
        ],
        providers = [Hooks],
    )]
    struct HooksModule;

    #[module(
        imports = [HooksModule],
        providers = [nest_rs_guards::GlobalGuards<(ThrottlerGuard,)>],
    )]
    struct HandRoutesApp;

    async fn app() -> TestApp {
        TestApp::builder()
            .module::<HandRoutesApp>()
            .build()
            .await
            .expect("boots")
    }

    #[tokio::test]
    async fn an_entry_answering_every_method_is_one_bucket_whatever_the_method() {
        let app = app().await;

        app.http()
            .get("/hooks/a")
            .send()
            .await
            .assert_status(StatusCode::OK);
        let purge = Method::from_bytes(b"PURGE").expect("an extension method");
        for method in [
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::HEAD,
            purge,
        ] {
            app.http()
                .request(method, "/hooks/b")
                .send()
                .await
                .assert_status(StatusCode::TOO_MANY_REQUESTS);
        }
    }

    #[tokio::test]
    async fn hand_registered_entries_of_two_methods_keep_their_own_budgets() {
        let app = app().await;

        for (method, status) in [
            (Method::GET, StatusCode::OK),
            (Method::POST, StatusCode::OK),
            (Method::GET, StatusCode::TOO_MANY_REQUESTS),
            (Method::POST, StatusCode::TOO_MANY_REQUESTS),
        ] {
            app.http()
                .request(method, "/hooks")
                .send()
                .await
                .assert_status(status);
        }
    }

    /// Each request a route of `Calls` answered, as the router handed it over: only the router
    /// states the template a request matched.
    static ROUTED: Mutex<Vec<Request>> = Mutex::new(Vec::new());

    /// A controller registering three routes by hand: two verbs of one template, and a second
    /// template of one of them.
    struct Calls;

    impl Discoverable for Calls {
        fn register(builder: ContainerBuilder) -> ContainerBuilder {
            let meta = nest_rs_http::__private::http_controller_meta(
                "Calls",
                "calls",
                "/calls",
                &[],
                Vec::new(),
                |_, routes| {
                    let call = || {
                        endpoint_fn(|request| {
                            ROUTED
                                .lock()
                                .expect("the kept requests' lock")
                                .push(request);
                            async { Ok(Response::builder().body("called")) }
                        })
                    };
                    routes.route(Method::GET, "/calls/a", call());
                    routes.route(Method::POST, "/calls/a", call());
                    routes.route(Method::GET, "/calls/b", call());
                },
            );
            builder
                .provide(Calls)
                .attach_meta::<Calls, nest_rs_http::HttpControllerMeta>(meta)
        }
    }

    #[module(
        imports = [
            ThrottlerModule::for_root(ThrottlerConfig {
                limit: 1,
                window: std::time::Duration::from_secs(60),
                }),
        ],
        providers = [Calls],
    )]
    struct CallsModule;

    #[module(
        imports = [CallsModule],
        providers = [nest_rs_guards::GlobalGuards<(ThrottlerGuard,)>],
    )]
    struct CallsApp;

    /// A route registered on the table by hand, as the table declares the one site of them all.
    static TABLE_ROUTE: Handler = declare_handler::<HttpRoutes>(HandlerDeclaration {
        unit: nest_rs_http::unit::REQUEST,
        host_name: "HttpRoutes",
        method: "route",
        address: "*",
        posture: Posture::Gated,
        meta: MetaLevels::default,
    });

    #[tokio::test]
    async fn a_hand_registered_route_s_key_is_the_route_table_s_route_on_its_verb_and_template() {
        let (app, keys) = super::recorded::<CallsApp>().await;

        let mut seen = Vec::new();
        for (method, path) in [
            (Method::GET, "/calls/a"),
            (Method::POST, "/calls/a"),
            (Method::GET, "/calls/b"),
        ] {
            app.http()
                .request(method, path)
                .send()
                .await
                .assert_status(StatusCode::OK);
            seen.push(keys.the_one());
        }
        assert_ne!(seen[0], seen[1], "two verbs of one template");
        assert_ne!(seen[0], seen[2], "two templates of one verb");

        let mut routed = ROUTED.lock().expect("the kept requests' lock").remove(0);
        assert_eq!(
            ServedAddress::route(routed.method().as_str(), routed.route()),
            ServedAddress::route("GET", Some("/calls/a")),
        );
        let guard = app
            .container()
            .get::<ThrottlerGuard>()
            .expect("ThrottlerModule registers the guard");
        check_request(
            &TABLE_ROUTE,
            [("ThrottlerGuard", &*guard as &dyn Guard)],
            &mut routed,
        )
        .await
        .unwrap_or_else(|denial| panic!("the recording store admits every hit: {denial:?}"));
        assert_eq!(
            keys.the_one(),
            seen[0],
            "the route table's `route`, at GET /calls/a"
        );
    }
}
