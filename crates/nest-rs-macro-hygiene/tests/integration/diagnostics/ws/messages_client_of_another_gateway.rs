//! A `#[messages]` method's reference parameter is its own gateway's handle: one
//! naming another gateway is refused at the parameter.

use nest_rs::ws::{WsClient, gateway, messages};

#[gateway(path = "/members")]
struct MembersGateway;

#[messages]
impl MembersGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) {}
}

#[gateway(path = "/lobby")]
struct LobbyGateway;

#[messages]
impl LobbyGateway {
    #[subscribe_message("relay")]
    #[public]
    async fn relay(&self, client: &WsClient<MembersGateway>) {
        let _ = client;
    }
}

fn main() {}
