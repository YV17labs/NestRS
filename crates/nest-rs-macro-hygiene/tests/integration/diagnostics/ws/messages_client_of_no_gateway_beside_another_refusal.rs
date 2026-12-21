//! A bare `WsClient` earns its one sentence beside whatever else `#[messages]`
//! refuses in the block, its body still checked against the handle; a method of
//! the block carrying no role is not read, and rustc asks for the argument.

use nest_rs::ws::{WsClient, gateway, messages};

#[gateway(path = "/lobby")]
struct LobbyGateway;

#[messages]
impl LobbyGateway {
    #[on_connect]
    #[public]
    async fn joined(&self, client: &WsClient) {
        client.join("lobby");
    }

    fn greet(&self, client: &WsClient) {
        let _ = client;
    }
}

fn main() {}
