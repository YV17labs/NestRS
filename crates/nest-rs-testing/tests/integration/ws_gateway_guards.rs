//! A gateway redeclaring a global guard runs it once on the WS upgrade, and a
//! denial short-circuits the upgrade; the framework's guards of a request are owed
//! nothing by a message declaring a `#[meta]`.

use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs_authn::{AuthError, AuthnGuard, DevelopmentOnlyGuard, PrincipalIdentity, Strategy};
use nest_rs_core::{AmbientValue, Layer, async_trait, injectable, module};
use nest_rs_guards::{Denial, GlobalGuards, Guard, GuardFor};
use nest_rs_http::{Request, StatusCode};
use nest_rs_oauth_server::ClientAuthenticationGuard;
use nest_rs_testing::{LogCapture, TestApp};
use nest_rs_ws::{WsModule, gateway, messages};
use tokio::sync::Mutex;

static COUNTER: AtomicUsize = AtomicUsize::new(0);
static GATE: Mutex<()> = Mutex::const_new(());

fn reset_counter() {
    COUNTER.store(0, Ordering::SeqCst);
}

fn counter() -> usize {
    COUNTER.load(Ordering::SeqCst)
}

/// Increments [`COUNTER`] every time it runs, then denies with `403`.
#[injectable]
#[derive(Default, Layer)]
struct CountingDenyGuard;

#[async_trait]
impl Guard for CountingDenyGuard {
    async fn check_http(
        &self,
        _cx: &mut nest_rs_core::UnitContext<'_>,
    ) -> std::result::Result<(), Denial> {
        COUNTER.fetch_add(1, Ordering::SeqCst);
        Err(Denial::forbidden("counted-and-denied"))
    }

    async fn check(
        &self,
        _cx: &mut nest_rs_core::UnitContext<'_>,
    ) -> std::result::Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<nest_rs_http::HttpView> for CountingDenyGuard {}

#[gateway(path = "/ws-bare")]
struct BareGateway;

#[messages]
impl BareGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) -> &'static str {
        "pong"
    }
}

#[gateway(path = "/ws-dup")]
#[use_guards(CountingDenyGuard)]
struct DupGateway;

#[messages]
impl DupGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) -> &'static str {
        "pong"
    }
}

#[module(imports = [WsModule], providers = [CountingDenyGuard, BareGateway, DupGateway])]
struct GatewayDedupModule;

#[module(imports = [GatewayDedupModule], providers = [GlobalGuards<(CountingDenyGuard,)>])]
struct GatewayDedupApp;

#[tokio::test]
async fn gateway_scope_guard_redeclared_against_global_runs_once() {
    let _gate = GATE.lock().await;
    reset_counter();

    let app = TestApp::builder()
        .module::<GatewayDedupApp>()
        .build()
        .await
        .expect("boots");

    // No upgrade headers: the guard fires before `WebSocket::from_request`.
    let resp = app.http().get("/ws-dup").send().await;
    resp.assert_status(StatusCode::FORBIDDEN);

    assert_eq!(
        counter(),
        1,
        "gateway-scope redeclaration of a global guard must not double-fire on the WS upgrade",
    );
}

#[tokio::test]
async fn bare_gateway_runs_global_guard_once() {
    let _gate = GATE.lock().await;
    reset_counter();

    let app = TestApp::builder()
        .module::<GatewayDedupApp>()
        .build()
        .await
        .expect("boots");

    let resp = app.http().get("/ws-bare").send().await;
    resp.assert_status(StatusCode::FORBIDDEN);

    assert_eq!(counter(), 1, "the global guard runs once on the WS upgrade");
}

#[derive(Clone)]
struct Caller;

impl AmbientValue for Caller {}

impl PrincipalIdentity for Caller {
    fn actor_id(&self) -> Option<String> {
        None
    }
}

#[injectable]
#[derive(Default)]
struct AnyCaller;

#[async_trait]
impl Strategy for AnyCaller {
    type Principal = Caller;

    async fn authenticate(&self, _request: &mut Request) -> Result<Caller, AuthError> {
        Ok(Caller)
    }
}

type AnyClientGuard = ClientAuthenticationGuard<AnyCaller>;
type AnyCallerGuard = AuthnGuard<AnyCaller>;

/// Every guard of the framework that checks a request alone.
#[gateway(path = "/ws-clients")]
#[use_guards(DevelopmentOnlyGuard, AnyClientGuard, AnyCallerGuard)]
struct ClientsGateway;

#[messages]
impl ClientsGateway {
    #[subscribe_message("ping")]
    #[meta("read by no guard")]
    async fn ping(&self) -> &'static str {
        "pong"
    }
}

#[module(
    imports = [WsModule],
    providers = [AnyCaller, DevelopmentOnlyGuard, AnyClientGuard, AnyCallerGuard, ClientsGateway],
)]
struct ClientsModule;

/// None of them reads a `#[meta]`, and no app can declare a message for them.
#[tokio::test]
async fn the_boot_names_no_guard_of_the_framework_over_a_message_declaring_meta() {
    let logs = LogCapture::install();
    TestApp::for_module::<ClientsModule>().await.expect("boots");
    let named: Vec<_> = logs
        .events()
        .into_iter()
        .filter(|line| line.target == "nest_rs::layers" && line.level == "warn")
        .collect();
    assert!(named.is_empty(), "{named:#?}");
}
