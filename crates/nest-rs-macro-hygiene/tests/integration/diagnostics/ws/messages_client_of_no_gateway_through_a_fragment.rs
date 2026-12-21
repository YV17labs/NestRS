//! A bare `WsClient` is refused at its own word wherever `#[messages]` reads it:
//! the type a `ty` fragment hands a reference, the reference a fragment hands
//! whole, and the one written in parentheses.

use nest_rs::ws::{WsClient, gateway, messages};

#[gateway(path = "/lobby")]
struct LobbyGateway;

macro_rules! lobby {
    ($handle:ty, $lent:ty) => {
        #[messages]
        impl LobbyGateway {
            #[subscribe_message("relay")]
            #[public]
            async fn relay(&self, client: &$handle) {
                let _ = client;
            }

            #[on_connect]
            async fn joined(&self, client: $lent) {
                let _ = client;
            }
        }
    };
}

lobby!(WsClient, &WsClient);

#[gateway(path = "/members")]
struct MembersGateway;

#[messages]
impl MembersGateway {
    #[on_connect]
    async fn joined(&self, client: &(WsClient)) {
        let _ = client;
    }
}

fn main() {}
