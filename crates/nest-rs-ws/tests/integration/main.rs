//! Integration tests mirroring `src/`; a message's unit of work is exercised
//! by `nest-rs-seaorm/tests/e2e/ws.rs`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod ambient;
mod gateway;
mod guard_chain;
mod message;
mod module;
mod server;
mod unit;
