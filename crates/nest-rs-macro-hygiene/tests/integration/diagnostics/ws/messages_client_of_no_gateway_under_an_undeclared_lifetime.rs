//! A bare `WsClient` borrowed for a lifetime its method does not declare earns
//! its one sentence at the word, and rustc's undeclared-lifetime error stays
//! where the developer wrote that lifetime, as the corrected parameter earns it.

use nest_rs::ws::{gateway, messages};

#[gateway(path = "/lobby")]
struct LobbyGateway;

#[messages]
impl LobbyGateway {
    #[on_connect]
    async fn joined(&self, client: &'b nest_rs::ws::WsClient) {
        client.join("lobby");
    }
}

fn main() {}
