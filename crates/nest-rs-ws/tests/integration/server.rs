//! Whose sockets one registry holds: gateways of one posture, never one open to
//! visitors beside one whose upgrade identifies a caller; and what a number or a
//! handle kept from one connection reaches on another.

use std::any::Any;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::__private::{Audience, audience};
use nest_rs_core::{
    Continuation, Layer, Module, RequestContinuation, TaskContext, UnitContext, WiringFailedError,
    async_trait, injectable, module,
};
use nest_rs_database::{
    Deferred, Executor, OpenUnit, Settlement, Unhonoured, UnitOfWork, UnitSpec,
};
use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase};
use nest_rs_http::{HttpView, StatusCode};
use nest_rs_testing::TestApp;
use nest_rs_testing::ws::{WsApp, WsSocket};
use nest_rs_ws::{Registry as _, WsClient, WsModule, WsServer, gateway, messages};
use parking_lot::Mutex;
use serde::{Serialize, Serializer};
use serde_json::Value;

/// The room every socket joins, whatever gateway it sits on.
const STAFF: &str = "staff";

/// Admits an upgrade carrying `x-member`, so a member is identified and a visitor
/// refused.
#[injectable]
#[derive(Default, Layer)]
struct MembersOnly;

#[async_trait]
impl Guard for MembersOnly {
    fn phase(&self) -> GuardPhase {
        GuardPhase::Authorization
    }

    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        match HttpView::of(cx)?.request().header("x-member") {
            Some(_) => Ok(()),
            None => Err(Denial::unauthorized("missing member header")),
        }
    }
}

impl GuardFor<HttpView> for MembersOnly {}

/// Admits an upgrade carrying `x-staff`: another guard than [`MembersOnly`], in the
/// other phase identifying a caller.
#[injectable]
#[derive(Default, Layer)]
struct StaffOnly;

#[async_trait]
impl Guard for StaffOnly {
    fn phase(&self) -> GuardPhase {
        GuardPhase::Authentication
    }

    async fn check(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        match HttpView::of(cx)?.request().header("x-staff") {
            Some(_) => Ok(()),
            None => Err(Denial::unauthorized("missing staff header")),
        }
    }
}

impl GuardFor<HttpView> for StaffOnly {}

#[gateway(path = "/members")]
#[use_guards(MembersOnly)]
struct MembersGateway;

#[messages]
impl MembersGateway {
    #[subscribe_message("here")]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }

    #[subscribe_message("number")]
    async fn number(&self, client: &WsClient) -> u64 {
        client.id()
    }

    #[subscribe_message("announce")]
    async fn announce(&self, client: &WsClient) -> usize {
        client
            .broadcast("announcement", &"members only")
            .expect("a string serializes")
    }

    #[subscribe_message("brief")]
    async fn brief(&self, client: &WsClient) -> usize {
        client
            .to(STAFF, "briefing", &"members only")
            .expect("a string serializes")
    }
}

#[gateway(path = "/members")]
struct VisitorsGateway;

#[messages]
impl VisitorsGateway {
    #[subscribe_message("here")]
    #[public]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }
}

#[gateway(path = "/staff")]
#[use_guards(StaffOnly)]
struct StaffGateway;

#[messages]
impl StaffGateway {
    #[subscribe_message("here")]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }
}

#[gateway(path = "/feed")]
struct FeedGateway;

#[messages]
impl FeedGateway {
    #[subscribe_message("here")]
    #[public]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }

    #[subscribe_message("shout")]
    #[public]
    async fn shout(&self, client: &WsClient) -> usize {
        client
            .broadcast("shouted", &"anyone")
            .expect("a string serializes")
    }
}

#[gateway(path = "/news")]
struct NewsGateway;

#[messages]
impl NewsGateway {
    #[subscribe_message("here")]
    #[public]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }
}

struct FeedNs;

#[gateway(path = "/feed", namespace = FeedNs)]
struct NamespacedFeedGateway;

#[messages]
impl NamespacedFeedGateway {
    #[subscribe_message("number")]
    #[public]
    async fn number(&self, client: &WsClient) -> u64 {
        client.id()
    }

    #[subscribe_message("here")]
    #[public]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }

    #[subscribe_message("shout")]
    #[public]
    async fn shout(&self, client: &WsClient) -> usize {
        client
            .broadcast("shouted", &"anyone")
            .expect("a string serializes")
    }
}

#[module(imports = [WsModule], providers = [MembersOnly, MembersGateway, FeedGateway])]
struct MixedModule;

#[module(imports = [WsModule], providers = [MembersOnly, MembersGateway, VisitorsGateway])]
struct OnePathModule;

#[module(
    imports = [WsModule],
    providers = [MembersOnly, MembersGateway, NamespacedFeedGateway],
)]
struct NamespacedModule;

#[gateway(path = "/ticker", namespace = FeedNs)]
struct TickerGateway;

#[messages]
impl TickerGateway {
    #[subscribe_message("here")]
    #[public]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }
}

#[gateway(path = "/vip", namespace = FeedNs)]
#[use_guards(MembersOnly)]
struct VipGateway;

#[messages]
impl VipGateway {
    #[subscribe_message("here")]
    async fn here(&self, client: &WsClient) -> &'static str {
        client.join(STAFF);
        "here"
    }
}

#[module(
    imports = [WsModule],
    providers = [MembersOnly, StaffOnly, MembersGateway, StaffGateway],
)]
struct GuardedModule;

#[module(imports = [WsModule], providers = [FeedGateway, NewsGateway])]
struct OpenModule;

#[module(
    imports = [WsModule],
    providers = [
        MembersOnly,
        StaffOnly,
        MembersGateway,
        StaffGateway,
        NamespacedFeedGateway,
        TickerGateway,
    ],
)]
struct TwoPairsModule;

#[module(imports = [WsModule], providers = [MembersOnly, NamespacedFeedGateway, VipGateway])]
struct MixedMarkerModule;

#[module(imports = [WsModule], providers = [WsServer<FeedNs>, NamespacedFeedGateway])]
struct HandProvidedModule;

/// Says whom it was written for.
struct WrittenFor;

impl Serialize for WrittenFor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match audience() {
            Audience::Caller => "the caller",
            _ => "others",
        })
    }
}

/// Every handle the peers' connections were given, in the order they connected.
#[injectable]
#[derive(Default)]
struct Kept {
    clients: Mutex<Vec<WsClient>>,
}

#[gateway(path = "/peers")]
struct PeersGateway {
    #[inject]
    kept: Arc<Kept>,
}

#[messages]
impl PeersGateway {
    #[on_connect]
    async fn joined(&self, client: &WsClient) {
        self.kept.clients.lock().push(client.clone());
        client.emit("joined", &WrittenFor).expect("serializes");
    }

    #[subscribe_message("tell")]
    #[public]
    async fn tell(&self) {
        for client in &*self.kept.clients.lock() {
            client.emit("told", &WrittenFor).expect("serializes");
        }
    }

    #[subscribe_message("tell_later")]
    #[public]
    async fn tell_later(&self, client: &WsClient) {
        let client = client.clone();
        let later = async move { client.emit("later", &WrittenFor).expect("serializes") };
        tokio::spawn(TaskContext::current().carry(later))
            .await
            .expect("the task ends");
    }

    #[subscribe_message("tell_once_committed")]
    #[public]
    async fn tell_once_committed(&self, client: &WsClient) {
        let client = client.clone();
        nest_rs_database::after_commit(async move {
            client.emit("committed", &WrittenFor).expect("serializes");
        })
        .await;
    }

    #[on_disconnect]
    async fn left(&self, client: &WsClient) {
        client.emit("left", &WrittenFor).expect("serializes");
    }
}

/// A binding holding what `after_commit` hands its units, as a driver does.
#[injectable]
#[derive(Default)]
struct CommittingUnits;

impl UnitOfWork for CommittingUnits {
    fn open(&self, _spec: &UnitSpec) -> Result<Box<dyn OpenUnit>, Unhonoured> {
        Ok(Box::new(HeldWork::default()))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

/// One unit's held work, run once it commits, under what the unit carried there.
#[derive(Clone, Default)]
struct HeldWork(Arc<Mutex<Vec<Deferred>>>);

impl Executor for HeldWork {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn after_commit(&self, work: Deferred) -> Option<Deferred> {
        let carried = RequestContinuation::capture(Continuation::Commit).expect("a unit runs");
        self.0.lock().push(Box::pin(carried.scope(work)));
        None
    }
}

impl OpenUnit for HeldWork {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::new(self.clone())
    }

    fn settle(self: Box<Self>, ok: bool) -> Pin<Box<dyn Future<Output = Settlement> + Send>> {
        let held = std::mem::take(&mut *self.0.lock());
        Box::pin(async move {
            if ok {
                for work in held {
                    work.await;
                }
            }
            Settlement::Settled
        })
    }
}

#[module(
    imports = [WsModule],
    providers = [Kept, PeersGateway, CommittingUnits as dyn UnitOfWork],
)]
struct PeersModule;

async fn served<M: Module + 'static>() -> WsApp {
    TestApp::builder()
        .module::<M>()
        .build_ws()
        .await
        .expect("the gateways boot")
}

/// `socket` once its gateway registered it and it sits in [`STAFF`].
async fn present(mut socket: WsSocket) -> WsSocket {
    socket.send("here", Value::Null).await;
    assert_eq!(socket.next_envelope().await["data"], "here");
    socket
}

async fn as_member(app: &WsApp, path: &str) -> WsSocket {
    present(app.socket(path).header("x-member", "1").connect().await).await
}

async fn as_staff(app: &WsApp, path: &str) -> WsSocket {
    present(app.socket(path).header("x-staff", "1").connect().await).await
}

async fn as_visitor(app: &WsApp, path: &str) -> WsSocket {
    present(app.socket(path).connect().await).await
}

/// How many sockets the push of `event` this socket asked for reached: its own
/// frame comes first, then the handler's count, through one ordered outbox.
async fn pushed(socket: &mut WsSocket, event: &str) -> Value {
    assert_eq!(socket.next_envelope().await["event"], event);
    socket.next_envelope().await["data"].take()
}

/// The number `socket`'s registry gave its connection.
async fn number(socket: &mut WsSocket) -> u64 {
    socket.send("number", Value::Null).await;
    socket.next_envelope().await["data"]
        .as_u64()
        .expect("a connection's number is a `u64`")
}

#[tokio::test]
async fn a_gateway_open_to_visitors_beside_a_guarded_one_refuses_the_boot() {
    let app = match TestApp::builder().module::<MixedModule>().build_ws().await {
        Ok(app) => app,
        Err(refused) => {
            let refused = format!("{refused:#}");
            assert!(
                refused.contains(
                    "the gateways `FeedGateway` at /feed and `MembersGateway` at /members share \
                     one connection registry"
                ),
                "{refused}",
            );
            assert!(refused.contains("`MembersOnly`"), "{refused}");
            return;
        }
    };

    let mut member = as_member(&app, "/members").await;
    let mut visitor = as_visitor(&app, "/feed").await;
    member.send("announce", Value::Null).await;
    let read_by_visitor = visitor.next_envelope().await;
    pushed(&mut member, "announcement").await;
    visitor.send("shout", Value::Null).await;
    let read_by_member = member.next_envelope().await;
    panic!(
        "the app boots: a visitor's socket reads {read_by_visitor} and a member's reads \
         {read_by_member}"
    );
}

/// `App::build` fails, so no transport is attached and no init hook runs: the refusal
/// holds in an app serving no HTTP, and one that pushes nothing.
#[tokio::test]
async fn an_open_gateway_beside_a_guarded_one_fails_the_gateways_wiring_in_a_headless_app() {
    let Err(refused) = TestApp::builder()
        .module::<MixedModule>()
        .build_headless()
        .await
    else {
        panic!("a registry holds a gateway open to visitors beside a guarded one");
    };
    let wiring = refused
        .downcast_ref::<WiringFailedError>()
        .unwrap_or_else(|| panic!("the wiring step refuses it: {refused:#}"));
    assert_eq!(wiring.registry, "nest_rs::ws::gateways");
    let cause = wiring.source.to_string();
    for said in [
        "`FeedGateway` at /feed",
        "`MembersGateway` at /members",
        "a guard identifying a caller at its upgrade, `MembersOnly`",
        "give `FeedGateway` another registry, `namespace = TheMarker` in its `#[gateway]`",
        "inject `Arc<WsServer<TheMarker>>` where a provider pushes to its sockets",
    ] {
        assert!(cause.contains(said), "{cause}");
    }
}

/// No `namespace` parts two gateways at one address: the transport refuses them, naming
/// both, whatever their postures.
#[tokio::test]
async fn two_gateways_of_two_postures_on_one_path_are_refused_by_that_path() {
    let Err(refused) = TestApp::builder()
        .module::<OnePathModule>()
        .build_ws()
        .await
    else {
        panic!("two gateways are served at one path");
    };
    let refused = format!("{refused:#}");
    for said in [
        "duplicate self-mounted endpoint path \"/members\"",
        "MembersGateway",
        "VisitorsGateway",
    ] {
        assert!(refused.contains(said), "{refused}");
    }
    assert!(!refused.contains("connection registry"), "{refused}");
}

#[tokio::test]
async fn two_gateways_on_one_path_boot_where_no_transport_serves_them() {
    let app = TestApp::builder()
        .module::<OnePathModule>()
        .build_headless()
        .await
        .expect("nothing serves the path the two gateways name");
    app.close().await;
}

#[tokio::test]
async fn a_namespace_on_the_open_gateway_keeps_every_push_on_its_own_side() {
    let app = served::<NamespacedModule>().await;
    assert_eq!(
        app.socket("/members").expect_refused().await,
        StatusCode::UNAUTHORIZED,
    );
    let mut member = as_member(&app, "/members").await;
    let mut visitor = as_visitor(&app, "/feed").await;

    member.send("announce", Value::Null).await;
    assert_eq!(pushed(&mut member, "announcement").await, 1);
    member.send("brief", Value::Null).await;
    assert_eq!(pushed(&mut member, "briefing").await, 1);
    visitor.send("shout", Value::Null).await;
    assert_eq!(pushed(&mut visitor, "shouted").await, 1);

    let server = app
        .container()
        .get::<WsServer>()
        .expect("`WsModule` provides the default registry");
    let reached = server
        .broadcast("notice", &"members only")
        .expect("a string serializes");
    assert_eq!(reached, 1);
    assert_eq!(member.next_envelope().await["event"], "notice");
    app.shutdown().await.expect("shuts down");
}

#[tokio::test]
async fn two_gateways_open_to_visitors_still_share_the_default_registry() {
    let app = served::<OpenModule>().await;
    let mut visitor = as_visitor(&app, "/feed").await;
    let mut reader = as_visitor(&app, "/news").await;

    visitor.send("shout", Value::Null).await;
    assert_eq!(pushed(&mut visitor, "shouted").await, 2);
    assert_eq!(reader.next_envelope().await["event"], "shouted");
    let server = app
        .container()
        .get::<WsServer>()
        .expect("`WsModule` provides the default registry");
    let reached = server
        .emit_to(STAFF, "notice", &"anyone")
        .expect("a string serializes");
    assert_eq!(reached, 2);
    app.shutdown().await.expect("shuts down");
}

#[tokio::test]
async fn two_gateways_behind_different_guards_still_share_the_default_registry() {
    let app = served::<GuardedModule>().await;
    let mut member = as_member(&app, "/members").await;
    let mut staff = as_staff(&app, "/staff").await;

    member.send("announce", Value::Null).await;
    assert_eq!(pushed(&mut member, "announcement").await, 2);
    member.send("brief", Value::Null).await;
    assert_eq!(pushed(&mut member, "briefing").await, 2);
    assert_eq!(staff.next_envelope().await["event"], "announcement");
    assert_eq!(staff.next_envelope().await["event"], "briefing");
    app.shutdown().await.expect("shuts down");
}

#[tokio::test]
async fn two_gateways_open_to_visitors_share_a_marker_beside_two_guarded_ones() {
    let app = served::<TwoPairsModule>().await;
    let mut member = as_member(&app, "/members").await;
    let mut staff = as_staff(&app, "/staff").await;
    let mut visitor = as_visitor(&app, "/feed").await;
    let mut ticker = as_visitor(&app, "/ticker").await;

    visitor.send("shout", Value::Null).await;
    assert_eq!(pushed(&mut visitor, "shouted").await, 2);
    assert_eq!(ticker.next_envelope().await["event"], "shouted");
    member.send("announce", Value::Null).await;
    assert_eq!(pushed(&mut member, "announcement").await, 2);
    assert_eq!(staff.next_envelope().await["event"], "announcement");

    let feed = app
        .container()
        .get::<WsServer<FeedNs>>()
        .expect("`WsModule` provides the marker's registry");
    let reached = feed
        .broadcast("notice", &"open to anyone")
        .expect("a string serializes");
    assert_eq!(reached, 2);
    app.shutdown().await.expect("shuts down");
}

#[tokio::test]
async fn a_marker_holds_gateways_of_one_posture_alone() {
    let Err(refused) = TestApp::builder()
        .module::<MixedMarkerModule>()
        .build_ws()
        .await
    else {
        panic!("a marker's registry holds a gateway open to visitors beside a guarded one");
    };
    let refused = format!("{refused:#}");
    assert!(
        refused.contains("share one connection registry"),
        "{refused}",
    );
    assert!(refused.contains("`MembersOnly`"), "{refused}");
}

#[tokio::test]
async fn a_markers_registry_provided_by_hand_is_a_duplicate_provider() {
    let Err(refused) = TestApp::builder()
        .module::<HandProvidedModule>()
        .build_headless()
        .await
    else {
        panic!("a marker's registry is provided twice");
    };
    let refused = format!("{refused:#}");
    assert!(
        refused.contains("duplicate provider: `WsServer<FeedNs>`"),
        "{refused}",
    );
}

#[tokio::test]
async fn a_number_one_registry_gave_names_no_connection_of_another() {
    let app = served::<NamespacedModule>().await;
    let mut member = as_member(&app, "/members").await;
    let mut visitor = as_visitor(&app, "/feed").await;
    let members_number = number(&mut member).await;
    let visitors_number = number(&mut visitor).await;
    let members = app
        .container()
        .get::<WsServer>()
        .expect("`WsModule` provides the default registry");
    let visitors = app
        .container()
        .get::<WsServer<FeedNs>>()
        .expect("`WsModule` provides the marker's registry");

    let whisper = "for the visitor";
    for (reached, sent) in [
        (false, members.emit(visitors_number, "whisper", &whisper)),
        (true, visitors.emit(visitors_number, "whisper", &whisper)),
        (false, visitors.emit(members_number, "whisper", &whisper)),
    ] {
        assert_eq!(sent.expect("a string serializes"), reached);
    }

    let mut member = present(member).await;
    assert_eq!(visitor.next_envelope().await["event"], "whisper");

    members.join(visitors_number, "visitors");
    let joined = members.emit_to("visitors", "whisper", &whisper);
    assert_eq!(joined.expect("a string serializes"), 0);
    members.leave(visitors_number, STAFF);
    member.send("brief", Value::Null).await;
    assert_eq!(pushed(&mut member, "briefing").await, 1);
    app.shutdown().await.expect("shuts down");
}

/// Whom the push of `event` this socket reads next was written for.
async fn written_for(socket: &mut WsSocket, event: &str) -> Value {
    let mut frame = socket.next_envelope().await;
    assert_eq!(frame["event"], event, "{frame}");
    frame["data"].take()
}

#[tokio::test]
async fn a_push_is_written_for_the_caller_in_its_own_connections_units_alone() {
    let app = served::<PeersModule>().await;
    let mut first = app.socket("/peers").connect().await;
    assert_eq!(written_for(&mut first, "joined").await, "the caller");
    let mut second = app.socket("/peers").connect().await;
    assert_eq!(written_for(&mut second, "joined").await, "the caller");

    first.send("tell", Value::Null).await;
    assert_eq!(written_for(&mut first, "told").await, "the caller");
    assert_eq!(written_for(&mut second, "told").await, "others");

    second.send("tell_later", Value::Null).await;
    assert_eq!(written_for(&mut second, "later").await, "the caller");

    let kept = app.container().get::<Kept>().expect("the module's own");
    let of_the_first = kept.clients.lock()[0].clone();
    assert!(
        of_the_first
            .emit("outside", &WrittenFor)
            .expect("serializes")
    );
    assert_eq!(written_for(&mut first, "outside").await, "others");
    app.shutdown().await.expect("shuts down");
}

#[tokio::test]
async fn work_held_for_its_commit_and_a_disconnect_hook_push_for_their_connections_caller() {
    let app = served::<PeersModule>().await;
    let mut socket = app.socket("/peers").connect().await;
    assert_eq!(written_for(&mut socket, "joined").await, "the caller");

    socket.send("tell_once_committed", Value::Null).await;
    assert_eq!(written_for(&mut socket, "committed").await, "the caller");

    // A socket the server closes is sent what its disconnect hook pushed, then the Close.
    app.shutdown().await.expect("shuts down");
    assert_eq!(written_for(&mut socket, "left").await, "the caller");
}
