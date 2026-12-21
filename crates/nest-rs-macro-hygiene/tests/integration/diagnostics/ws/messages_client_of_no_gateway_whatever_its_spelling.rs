//! A bare `WsClient` earns its one sentence whatever is written around it — a
//! mutable reference, `'static`, a path or `Self` before the word, or a type of
//! the app's own named `WsClient` — and the block goes on as if the parameter
//! read `&WsClient<Self>`, keeping a lifetime the method declares: no second
//! error, and each body is checked against the handle, the one naming that
//! lifetime included.

use nest_rs::ws::{gateway, messages};

#[gateway(path = "/lobby")]
struct LobbyGateway;

#[messages]
impl LobbyGateway {
    #[subscribe_message("relay")]
    #[public]
    async fn relay(&self, client: &mut nest_rs::ws::WsClient) {
        let _ = client.broadcast("relayed", &1_u8);
    }

    #[subscribe_message("seen")]
    #[public]
    fn seen<'a>(&self, client: &'a nest_rs::ws::WsClient) -> u64 {
        let lent: &'a nest_rs::ws::WsClient<Self> = client;
        lent.id().number()
    }

    #[on_connect]
    async fn joined(&self, client: &'static nest_rs::ws::WsClient) {
        client.join("lobby");
    }
}

mod aliased {
    use nest_rs::ws::{gateway, messages};

    type WsClient = nest_rs::ws::WsClient<MembersGateway>;

    #[gateway(path = "/members")]
    pub struct MembersGateway;

    #[messages]
    impl MembersGateway {
        #[on_disconnect]
        async fn left(&self, client: &WsClient) {
            client.leave("members");
        }
    }
}

mod owned {
    use nest_rs::ws::{gateway, messages};

    struct WsClient;

    #[gateway(path = "/visitors")]
    pub struct VisitorsGateway;

    #[messages]
    impl VisitorsGateway {
        #[subscribe_message("count")]
        #[public]
        async fn count(&self, client: &WsClient) -> u64 {
            client.id().number()
        }
    }
}

mod through_self {
    use nest_rs::ws::{gateway, messages};

    #[gateway(path = "/guests")]
    pub struct GuestsGateway;

    #[messages]
    impl GuestsGateway {
        #[on_connect]
        async fn joined(&self, client: &Self::WsClient) {
            client.join("guests");
        }
    }
}

fn main() {}
