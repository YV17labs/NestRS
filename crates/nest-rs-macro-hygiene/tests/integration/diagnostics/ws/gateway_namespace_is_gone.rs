//! `#[gateway(namespace = …)]` is gone: a gateway's sockets sit in a registry of
//! its own, and the refusal says what to write.

use nest_rs::ws::{gateway, messages};

struct ChatNs;

#[gateway(path = "/ws", namespace = ChatNs)]
struct ChatGateway;

#[messages]
impl ChatGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) {}
}

fn main() {}
