//! Wiring a gateway: a listed gateway brings the registry it reads and the HTTP
//! transport it upgrades from, a port importing `WsModule` opens nothing, and a
//! registry naming no gateway, or one no module opens, refuses the boot naming
//! its cause.

use std::sync::Arc;

use nest_rs_core::{
    App, AppLifecycle, Collecting, ContainerBuilder, Discoverable, Module, Registering, injectable,
    module, target,
};
use nest_rs_http::{HttpConfig, HttpModule, StatusCode};
use nest_rs_testing::{HeadlessApp, LogCapture, TestApp};
use nest_rs_ws::{WsConfig, WsModule, WsServer, gateway, messages};

#[gateway(path = "/wired")]
struct WiredGateway;

#[messages]
impl WiredGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) -> String {
        "pong".into()
    }
}

/// An adapter as a developer writes it: the gateway, and nothing of the edge's.
#[module(providers = [WiredGateway])]
struct WiredModule;

/// The app `M` composes, booted with no transport started.
async fn booted<M: Module>() -> HeadlessApp {
    HeadlessApp::builder()
        .module::<M>()
        .build_headless()
        .await
        .expect("the module boots")
}

#[tokio::test]
async fn a_listed_gateway_brings_the_registry_and_the_transport_it_upgrades_from() {
    let app = booted::<WiredModule>().await;

    assert!(app.container().get::<WsServer<WiredGateway>>().is_some());
    assert!(
        app.container().get::<WsConfig>().is_some(),
        "the bare import reads the edge's variables",
    );
    assert_eq!(app.attached_transports(), ["http"]);
}

/// The port a gateway's adapter imports: it pushes to clients, and a binary
/// reaching it without the adapter, a worker, must open no listener.
#[injectable]
struct Pusher {
    #[inject]
    server: Arc<WsServer<WiredGateway>>,
}

#[module(imports = [WsModule], providers = [Pusher])]
struct PushingPortModule;

#[tokio::test]
async fn a_port_importing_the_registry_opens_no_listener() {
    let app = booted::<PushingPortModule>().await;

    assert_eq!(
        app.container()
            .get::<Pusher>()
            .map(|pusher| pusher.server.connection_count()),
        Some(0),
    );
    assert!(app.attached_transports().is_empty());
}

/// The gateway's adapter beside the pinned transport, on a free loopback port.
#[module(imports = [HttpModule::for_root(loopback()), WiredModule])]
struct ServedWiredModule;

fn loopback() -> HttpConfig {
    HttpConfig {
        host: "127.0.0.1".into(),
        port: 0,
        ..HttpConfig::default()
    }
}

#[tokio::test]
async fn a_pinned_transport_serves_a_listed_gateway() {
    let logs = LogCapture::install();
    let app = App::builder()
        .module::<ServedWiredModule>()
        .build()
        .await
        .expect("the module boots");
    let lifecycle = app
        .container()
        .get::<AppLifecycle>()
        .expect("every app is seeded its lifecycle");

    let running = tokio::spawn(app.run());
    assert!(lifecycle.ready().await, "the app serves");
    running.abort();

    logs.expect_one(target::APP, "app ready");
}

#[gateway(path = "/rooms")]
struct RoomsGateway;

#[messages]
impl RoomsGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) -> String {
        "pong".into()
    }
}

#[module(providers = [RoomsGateway])]
struct RoomsModule;

#[tokio::test]
async fn a_listed_gateway_brings_a_registry_of_its_own() {
    let app = App::builder()
        .module::<RoomsModule>()
        .build()
        .await
        .expect("the gateway's registry comes with it");
    assert!(
        app.container().get::<WsServer<RoomsGateway>>().is_some(),
        "the gateway's registry is installed by WsModule's WsRegistries provider",
    );
}

/// The pushing service lives in a module the gateway's module imports, so it is
/// registered before the gateway.
#[injectable]
struct RoomsNotifier {
    #[inject]
    server: Arc<WsServer<RoomsGateway>>,
}

impl RoomsNotifier {
    fn live(&self) -> usize {
        self.server.connection_count()
    }
}

#[module(imports = [WsModule], providers = [RoomsNotifier])]
struct RoomsFeatureModule;

#[module(imports = [RoomsFeatureModule], providers = [RoomsGateway])]
struct RoomsAdapterModule;

#[tokio::test]
async fn a_service_in_a_module_the_gateway_imports_still_resolves_the_registry() {
    let app = App::builder()
        .module::<RoomsAdapterModule>()
        .build()
        .await
        .expect("the registry's owner is a leaf module, so import order is irrelevant");
    let notifier = app
        .container()
        .get::<RoomsNotifier>()
        .expect("RoomsNotifier is built");
    assert_eq!(notifier.live(), 0, "and it holds a real, empty registry");
}

/// No `#[gateway]` struct: no registry is linked for it.
struct NoGateway;

#[injectable]
struct Stray {
    #[inject]
    #[expect(dead_code, reason = "the boot refuses before anything reads it")]
    server: Arc<WsServer<NoGateway>>,
}

#[module(imports = [WsModule], providers = [Stray])]
struct StrayModule;

/// What the boot refuses `M` with, every cause in its chain.
async fn refusal<M: Module>() -> String {
    match HeadlessApp::builder().module::<M>().build_headless().await {
        Ok(_) => panic!("the app must not boot"),
        Err(err) => format!("{err:#}"),
    }
}

/// The remedy a registry missing for want of `WsModule` prescribes.
const IMPORT_WS_MODULE: &str = "Import `nest_rs::ws::WsModule`";

#[tokio::test]
async fn a_registry_naming_no_gateway_refuses_the_boot_with_its_remedy() {
    let refusal = refusal::<StrayModule>().await;
    let remedy = <WsServer<NoGateway> as nest_rs_core::CarriesRemedy>::remedy();
    assert!(refusal.contains(&*remedy), "{refusal}");
    assert!(
        !remedy.contains(IMPORT_WS_MODULE),
        "`StrayModule` imports `WsModule` already; the cause is `NoGateway`: {remedy}",
    );
}

/// A linked gateway's registry, injected where nothing imports `WsModule`.
#[module(providers = [Pusher])]
struct NoWsPortModule;

#[tokio::test]
async fn a_linked_gateways_registry_unopened_refuses_the_boot_naming_ws_module() {
    let refusal = refusal::<NoWsPortModule>().await;
    let remedy = <WsServer<WiredGateway> as nest_rs_core::CarriesRemedy>::remedy();
    assert!(refusal.contains(&*remedy), "{refusal}");
    assert!(remedy.contains(IMPORT_WS_MODULE), "{remedy}");
}

/// What `App::run` files for a host whose edge nothing in the boot imports.
const UNSERVED: &str = "host not served: its edge's transport is not attached";

/// What it files for an instance, which this edge does not mount.
const INSTANCE: &str = "host not served: its edge does not mount an instance";

/// Registered as `#[module]` registers a provider it lists, with nothing of the
/// edge's beside it.
struct HandRegistersWired;

impl Module for HandRegistersWired {
    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        <WiredGateway as Discoverable>::register(builder)
    }
}

#[tokio::test]
async fn a_gateway_registered_by_hand_with_no_transport_is_named_at_run() {
    let logs = LogCapture::install();
    App::builder()
        .module::<HandRegistersWired>()
        .build()
        .await
        .expect("the module boots")
        .run()
        .await
        .expect("an app serving nothing stops cleanly");

    let unserved = logs.expect_one(target::APP, UNSERVED);
    assert_eq!(unserved.field("host").as_deref(), Some("WiredGateway"));
    assert_eq!(
        unserved.field("import").as_deref(),
        Some("HttpModule, WsModule")
    );
    logs.expect_none(target::APP, INSTANCE);
}

/// The same registration, beside what that line says to import.
struct HandRegistersWiredBesideItsEdge;

impl Module for HandRegistersWiredBesideItsEdge {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder.import::<HttpModule>().import::<WsModule>()
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        <WiredGateway as Discoverable>::register(
            builder.import::<HttpModule>().import::<WsModule>(),
        )
    }
}

#[module(imports = [HandRegistersWiredBesideItsEdge])]
struct FollowedTheLineRoot;

#[tokio::test]
async fn a_gateway_registered_by_hand_beside_its_edge_is_served() {
    let app = TestApp::for_module::<FollowedTheLineRoot>()
        .await
        .expect("the module boots");
    let reply = app.http().get("/wired").send().await;
    assert_ne!(reply.0.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_gateway_seeded_with_no_transport_is_told_its_edge_mounts_no_instance() {
    let logs = LogCapture::install();
    App::builder()
        .provide(WiredGateway)
        .build()
        .await
        .expect("the app boots")
        .run()
        .await
        .expect("an app serving nothing stops cleanly");

    let instance = logs.expect_one(target::APP, INSTANCE);
    assert_eq!(instance.field("host").as_deref(), Some("WiredGateway"));
    logs.expect_none(target::APP, UNSERVED);
}

#[module(imports = [HttpModule, WsModule])]
struct EdgeAlone;

/// Not there beside its edge either, which is why the line does not name it.
#[tokio::test]
async fn a_gateway_seeded_beside_its_edge_serves_nothing() {
    let app = TestApp::builder()
        .provide(WiredGateway)
        .module::<EdgeAlone>()
        .build()
        .await
        .expect("the module boots");
    app.http()
        .get("/wired")
        .send()
        .await
        .assert_status(StatusCode::NOT_FOUND);
}
