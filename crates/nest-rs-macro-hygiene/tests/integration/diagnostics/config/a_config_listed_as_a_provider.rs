//! A `#[config]` is loaded for the provider injecting it and listed by no module:
//! the refusal says so, bare and under a trait, never to decorate it again.

use nest_rs::config::config;
use nest_rs::core::module;

trait Endpoint: Send + Sync {}

#[config(namespace = "payments")]
#[derive(Clone, Debug, Default)]
struct PaymentsConfig {
    endpoint: String,
}

impl Endpoint for PaymentsConfig {}

#[module(providers = [PaymentsConfig])]
struct PaymentsModule;

#[module(providers = [PaymentsConfig as dyn Endpoint])]
struct EndpointModule;

fn main() {}
