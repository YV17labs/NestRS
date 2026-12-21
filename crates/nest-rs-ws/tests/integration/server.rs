//! A gateway's registry: its sockets alone hear its pushes, whatever another
//! gateway's posture.

use std::time::Duration;

use nest_rs_core::{Layer, UnitContext, async_trait, injectable, module};
use nest_rs_guards::{Denial, Guard, GuardFor, GuardPhase};
use nest_rs_http::{HttpView, StatusCode};
use nest_rs_testing::TestApp;
use nest_rs_testing::ws::{WsApp, WsSocket};
use nest_rs_ws::{ConnId, Gateway, WsClient, WsReply, WsServer, WsView, gateway, messages};

/// The room both gateways' sockets join.
const STAFF: &str = "staff";

/// The id the members' `keep` handler kept, pushed to once its message is over.
static KEPT: std::sync::Mutex<Option<ConnId>> = std::sync::Mutex::new(None);

/// The id the lobby's `keep` handler kept, read for its number alone.
static LOBBY_KEPT: std::sync::Mutex<Option<ConnId>> = std::sync::Mutex::new(None);

/// A room no handler joins.
const KEPT_ROOM: &str = "kept";

/// What a socket waits for a frame that must not come.
const QUIET: Duration = Duration::from_millis(150);

/// Admits an upgrade carrying `x-member`, so a members' socket is authenticated
/// and a visitor's is refused.
#[injectable]
#[derive(Default, Layer)]
struct MembersOnly;

#[async_trait]
impl Guard for MembersOnly {
    fn phase(&self) -> GuardPhase {
        GuardPhase::Authorization
    }

    async fn check_http(&self, cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        match HttpView::of(cx)?.request().header("x-member") {
            Some(_) => Ok(()),
            None => Err(Denial::unauthorized("missing member header")),
        }
    }

    async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<HttpView> for MembersOnly {}
impl GuardFor<WsView> for MembersOnly {}

#[gateway(path = "/members")]
#[use_guards(MembersOnly)]
struct MembersGateway;

#[messages]
impl MembersGateway {
    #[subscribe_message("here")]
    async fn here(&self, client: &WsClient<Self>) -> &'static str {
        client.join(STAFF);
        "here"
    }

    #[subscribe_message("announce")]
    async fn announce(&self, client: &WsClient<Self>) -> usize {
        client
            .broadcast("announcement", &"members only")
            .expect("a string serializes")
    }

    #[subscribe_message("brief")]
    async fn brief(&self, client: &WsClient<Self>) -> usize {
        client
            .to(STAFF, "briefing", &"members only")
            .expect("a string serializes")
    }

    #[subscribe_message("keep")]
    async fn keep(&self, client: &WsClient<Self>) -> &'static str {
        *KEPT.lock().expect("no test poisons it") = Some(client.id());
        "kept"
    }
}

#[gateway(path = "/lobby")]
struct LobbyGateway;

#[messages]
impl LobbyGateway {
    #[subscribe_message("here")]
    #[public]
    async fn here(&self, client: &WsClient<Self>) -> &'static str {
        client.join(STAFF);
        "here"
    }

    #[subscribe_message("shout")]
    #[public]
    async fn shout(&self, client: &WsClient<Self>) -> usize {
        client
            .broadcast("shouted", &"anyone")
            .expect("a string serializes")
    }

    #[subscribe_message("keep")]
    #[public]
    async fn keep(&self, client: &WsClient<Self>) -> &'static str {
        *LOBBY_KEPT.lock().expect("no test poisons it") = Some(client.id());
        "kept"
    }
}

#[module(providers = [MembersOnly, MembersGateway, LobbyGateway])]
struct TwoPosturesModule;

async fn served() -> WsApp {
    TestApp::builder()
        .module::<TwoPosturesModule>()
        .build_ws()
        .await
        .expect("both gateways boot")
}

/// A member and a visitor, each in the `staff` room of its own gateway.
async fn present(app: &WsApp) -> (WsSocket, WsSocket) {
    let mut member = app
        .socket("/members")
        .header("x-member", "1")
        .connect()
        .await;
    let mut visitor = app.socket("/lobby").connect().await;
    for socket in [&mut member, &mut visitor] {
        socket.send("here", serde_json::Value::Null).await;
        assert_eq!(socket.next_envelope().await["data"], "here");
    }
    (member, visitor)
}

/// The frame of `event` a push sent, then the count its handler answered.
async fn pushed(socket: &mut WsSocket, event: &str) -> serde_json::Value {
    assert_eq!(socket.next_envelope().await["event"], event);
    socket.next_envelope().await["data"].take()
}

#[tokio::test]
async fn a_members_broadcast_and_room_emit_never_reach_a_visitors_socket() {
    let app = served().await;
    assert_eq!(
        app.socket("/members").expect_refused().await,
        StatusCode::UNAUTHORIZED,
        "the two gateways' postures differ",
    );
    let (mut member, mut visitor) = present(&app).await;

    member.send("announce", serde_json::Value::Null).await;
    assert_eq!(pushed(&mut member, "announcement").await, 1);
    member.send("brief", serde_json::Value::Null).await;
    assert_eq!(pushed(&mut member, "briefing").await, 1);

    visitor.expect_silence(QUIET).await;
    app.shutdown().await.expect("shuts down");
}

#[tokio::test]
async fn a_visitors_broadcast_never_reaches_a_members_socket() {
    let app = served().await;
    let (mut member, mut visitor) = present(&app).await;

    visitor.send("shout", serde_json::Value::Null).await;
    assert_eq!(pushed(&mut visitor, "shouted").await, 1);

    member.expect_silence(QUIET).await;
    app.shutdown().await.expect("shuts down");
}

#[tokio::test]
async fn a_provider_reaches_the_sockets_of_the_gateway_it_names_and_no_other() {
    let app = served().await;
    let (mut member, mut visitor) = present(&app).await;

    let members = app
        .container()
        .get::<WsServer<MembersGateway>>()
        .expect("the members' gateway has a registry of its own");
    assert_eq!(
        members
            .broadcast("notice", &"x")
            .expect("a string serializes"),
        1
    );
    assert_eq!(member.next_envelope().await["event"], "notice");
    visitor.expect_silence(QUIET).await;

    let lobby = app
        .container()
        .get::<WsServer<LobbyGateway>>()
        .expect("the lobby's gateway has a registry of its own");
    assert_eq!(lobby.connection_count(), 1);
    app.shutdown().await.expect("shuts down");
}

/// A handle made outside a connection holds a registry of its own: a gateway's
/// broadcast through it reaches no socket of that gateway, nor of another.
#[tokio::test]
async fn a_handle_made_outside_a_connection_reaches_no_socket_of_its_gateway() {
    let app = served().await;
    let (mut member, mut visitor) = present(&app).await;

    let reply = MembersGateway
        .dispatch(&WsClient::for_test(), "announce", serde_json::Value::Null)
        .await;
    assert!(
        matches!(reply, WsReply::Reply(ref sent) if *sent == 0),
        "the handle's registry holds its own connection alone, which drops: {reply:?}",
    );

    member.expect_silence(QUIET).await;
    visitor.expect_silence(QUIET).await;
    app.shutdown().await.expect("shuts down");
}

/// What outlives a message is the id its handler kept: its gateway's registry
/// answers it on the socket it names, and another gateway's does not, though that
/// one holds a connection numbered the same.
#[tokio::test]
async fn an_id_a_handler_kept_answers_at_its_gateways_registry_and_no_other() {
    let app = served().await;
    let (mut member, mut visitor) = present(&app).await;
    let mut other_member = app
        .socket("/members")
        .header("x-member", "1")
        .connect()
        .await;

    member.send("keep", serde_json::Value::Null).await;
    assert_eq!(member.next_envelope().await["data"], "kept");
    let kept = KEPT
        .lock()
        .expect("no test poisons it")
        .expect("the handler kept its id");
    visitor.send("keep", serde_json::Value::Null).await;
    assert_eq!(visitor.next_envelope().await["data"], "kept");
    let lobby_kept = LOBBY_KEPT
        .lock()
        .expect("no test poisons it")
        .expect("the lobby's handler kept its id");
    assert_eq!(
        lobby_kept.number(),
        kept.number(),
        "the lobby's one connection is numbered as the member's",
    );
    assert_ne!(lobby_kept, kept, "two registries issue two ids");

    let members = app
        .container()
        .get::<WsServer<MembersGateway>>()
        .expect("the members' gateway has a registry of its own");
    let lobby = app
        .container()
        .get::<WsServer<LobbyGateway>>()
        .expect("the lobby's gateway has a registry of its own");

    assert!(
        !lobby
            .emit(kept, "direct", &"x")
            .expect("a string serializes"),
        "another gateway's registry did not issue the id"
    );
    lobby.join(kept, KEPT_ROOM);
    assert_eq!(
        lobby
            .emit_to(KEPT_ROOM, "roomed", &"x")
            .expect("a string serializes"),
        0,
        "joining by an id it did not issue puts no socket in its room"
    );

    assert!(
        members
            .emit(kept, "direct", &"x")
            .expect("a string serializes")
    );
    assert_eq!(member.next_envelope().await["event"], "direct");
    members.join(kept, KEPT_ROOM);
    assert_eq!(
        members
            .emit_to(KEPT_ROOM, "roomed", &"x")
            .expect("a string serializes"),
        1
    );
    assert_eq!(member.next_envelope().await["event"], "roomed");
    members.leave(kept, KEPT_ROOM);
    assert_eq!(
        members
            .emit_to(KEPT_ROOM, "roomed", &"x")
            .expect("a string serializes"),
        0
    );

    tokio::join!(
        visitor.expect_silence(QUIET),
        other_member.expect_silence(QUIET)
    );
    app.shutdown().await.expect("shuts down");
}
