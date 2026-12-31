//! Integration tests organized by concern rather than mirroring `src/`: this
//! crate's suite drives the whole framework.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod access_contract;
mod assertions;
mod bearer;
mod chain_answers;
mod client;
mod config;
mod cors;
mod country_file;
mod database;
mod denial_codes;
mod denial_lines;
mod destructured_args;
mod endpoint_guards;
mod env_cascade;
mod exception_filters;
mod fail_secure_boot;
mod field_pipes;
mod graphql;
mod guard_markers;
mod guards;
mod harness_parity;
mod http;
mod https_peer;
mod interceptors;
mod layer_pool;
mod lifecycle_hooks;
mod mail_capture;
mod mcp;
mod operation_lines;
mod pipe_codes;
mod pipes;
mod reflector;
mod request_scope;
mod retired_keys;
mod setups;
mod shutdown;
mod silent_peer;
mod transient_scope;
mod transport_parity;
mod units;
mod versioning_filters;
mod ws;
mod ws_gateway_guards;

use nest_rs_core::WiringFailedError;
use nest_rs_testing::HeadlessApp;

/// The wiring a headless boot refused with, and the chain it says.
pub(crate) fn refused_wiring(
    result: anyhow::Result<HeadlessApp>,
    expectation: &str,
) -> (&'static str, String) {
    let Err(err) = result else {
        panic!("{expectation}");
    };
    let chain = format!("{err:#}");
    let wiring = err
        .downcast_ref::<WiringFailedError>()
        .unwrap_or_else(|| panic!("the kernel's wiring step refuses it: {chain}"));
    (wiring.registry, chain)
}
