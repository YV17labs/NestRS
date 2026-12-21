//! Whose sockets one registry holds: gateways of one posture, never one open to
//! visitors beside one whose upgrade identifies a caller.

use nest_rs_core::{Layer, Module, UnitContext, async_trait, injectable, module};
use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase};
use nest_rs_http::{HttpView, StatusCode};
use nest_rs_testing::TestApp;
use nest_rs_testing::ws::{WsApp, WsSocket};
use nest_rs_ws::{WsClient, WsModule, WsServer, gateway, messages};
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

#[gateway(path = "/staff")]
#[use_guards(MembersOnly)]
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

struct FeedNs;

#[gateway(path = "/feed", namespace = FeedNs)]
struct NamespacedFeedGateway;

#[messages]
impl NamespacedFeedGateway {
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

#[module(
    imports = [WsModule],
    providers = [MembersOnly, MembersGateway, NamespacedFeedGateway],
)]
struct NamespacedModule;

#[module(imports = [WsModule], providers = [MembersOnly, MembersGateway, StaffGateway])]
struct GuardedModule;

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

async fn as_visitor(app: &WsApp, path: &str) -> WsSocket {
    present(app.socket(path).connect().await).await
}

/// How many sockets the push of `event` this socket asked for reached: its own
/// frame comes first, then the handler's count, through one ordered outbox.
async fn pushed(socket: &mut WsSocket, event: &str) -> Value {
    assert_eq!(socket.next_envelope().await["event"], event);
    socket.next_envelope().await["data"].take()
}

#[tokio::test]
async fn a_gateway_open_to_visitors_beside_a_guarded_one_refuses_the_boot() {
    let app = match TestApp::builder().module::<MixedModule>().build_ws().await {
        Ok(app) => app,
        Err(refused) => {
            let refused = format!("{refused:#}");
            assert!(
                refused
                    .contains("the gateways at /feed and /members share one connection registry"),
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
async fn two_guarded_gateways_still_share_the_default_registry() {
    let app = served::<GuardedModule>().await;
    let mut member = as_member(&app, "/members").await;
    let mut staff = as_member(&app, "/staff").await;

    member.send("announce", Value::Null).await;
    assert_eq!(pushed(&mut member, "announcement").await, 2);
    member.send("brief", Value::Null).await;
    assert_eq!(pushed(&mut member, "briefing").await, 2);
    assert_eq!(staff.next_envelope().await["event"], "announcement");
    assert_eq!(staff.next_envelope().await["event"], "briefing");
    app.shutdown().await.expect("shuts down");
}
