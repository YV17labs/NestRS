//! A connection's handle names its gateway: a handler of one gateway cannot lend
//! it to another's `dispatch`, nor to its handler called as a function.

use nest_rs::ws::{Gateway, WsClient, gateway, messages};

#[gateway(path = "/members")]
struct MembersGateway;

#[messages]
impl MembersGateway {
    #[subscribe_message("announce")]
    #[public]
    async fn announce(&self, client: &WsClient<Self>) -> usize {
        client
            .broadcast("announcement", &"members only")
            .unwrap_or_default()
    }
}

#[gateway(path = "/lobby")]
struct LobbyGateway;

#[messages]
impl LobbyGateway {
    #[subscribe_message("relay")]
    #[public]
    async fn relay(&self, client: &WsClient<Self>) {
        let _ = MembersGateway
            .dispatch(client, "announce", nest_rs::ws::serde_json::Value::Null)
            .await;
        let _ = MembersGateway.announce(client).await;
    }
}

fn main() {}
