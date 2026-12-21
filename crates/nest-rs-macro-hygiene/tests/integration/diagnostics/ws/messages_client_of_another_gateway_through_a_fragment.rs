//! A handle typed for another gateway is refused at the word the developer
//! wrote, behind a `ty` fragment as written out.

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

macro_rules! lobby {
    ($handle:ty) => {
        #[messages]
        impl LobbyGateway {
            #[subscribe_message("relay")]
            #[public]
            async fn relay(&self, client: &$handle) {
                let _ = client;
            }
        }
    };
}

lobby!(WsClient<MembersGateway>);

fn main() {}
