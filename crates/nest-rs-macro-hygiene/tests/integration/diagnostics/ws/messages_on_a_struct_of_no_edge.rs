//! `#[messages]` on a struct no `#[gateway]` decorates calls the struct's own
//! functions, which rustc finds missing: no other edge's hidden trait is offered
//! in their place.

use nest_rs::ws::messages;

struct BareGateway;

#[messages]
impl BareGateway {
    #[subscribe_message("ping")]
    #[public]
    async fn ping(&self) -> &'static str {
        "pong"
    }
}

fn main() {}
