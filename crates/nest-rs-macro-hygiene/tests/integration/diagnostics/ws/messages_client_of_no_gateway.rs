//! A `#[messages]` method's reference parameter is its own gateway's handle: a
//! bare `WsClient`, which names no gateway, is refused at the parameter, on a
//! hook and on a handler, empty angle brackets included.

use nest_rs::ws::{WsClient, gateway, messages};

#[gateway(path = "/lobby")]
struct LobbyGateway;

#[messages]
impl LobbyGateway {
    #[on_connect]
    async fn joined(&self, client: &WsClient) {
        let _ = client;
    }

    #[subscribe_message("relay")]
    #[public]
    async fn relay(&self, client: &WsClient) {
        let _ = client;
    }

    #[on_disconnect]
    async fn left(&self, client: &WsClient<>) {
        let _ = client;
    }
}

fn main() {}
