//! What a framework module provides, held by value, would be one of the host's
//! own: a bus no listener is subscribed to, a registry holding no connection, a
//! service the app's keys never reach. It is refused at the field.

use nest_rs::authn::JwtService;
use nest_rs::core::injectable;
use nest_rs::events::EventBus;
use nest_rs::ws::{WsServer, gateway, messages};

#[gateway(path = "/chat")]
struct ChatGateway;

#[messages]
impl ChatGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) {}
}

#[injectable]
#[derive(Default)]
struct PostsService {
    events: EventBus,
    sockets: WsServer<ChatGateway>,
    jwt: Option<JwtService>,
}

fn main() {}
