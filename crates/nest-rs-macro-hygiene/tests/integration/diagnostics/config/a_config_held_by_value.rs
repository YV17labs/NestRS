//! A `#[config]` held by value is its `Default`, whatever the environment says:
//! an empty secret, a limit nobody set. It is refused at the field on every host,
//! an edge's included.

use nest_rs::config::config;
use nest_rs::core::injectable;
use nest_rs::http::{controller, routes};

#[config(namespace = "payments")]
#[derive(Clone, Debug, Default)]
struct PaymentsConfig {
    endpoint: String,
}

#[injectable]
#[derive(Default)]
struct PaymentsService {
    config: PaymentsConfig,
}

#[controller(path = "/payments")]
#[derive(Default)]
struct PaymentsController {
    config: Option<PaymentsConfig>,
}

#[routes]
impl PaymentsController {
    #[get("/")]
    #[public]
    async fn endpoint(&self) -> String {
        self.config.clone().unwrap_or_default().endpoint
    }
}

fn main() {}
