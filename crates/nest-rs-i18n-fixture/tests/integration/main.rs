//! What an app of several languages says, edge by edge.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod cache;
mod edges;
mod http;
mod mail;
mod principal;
mod queue;
mod refusal;
mod sentence;
mod validation;
