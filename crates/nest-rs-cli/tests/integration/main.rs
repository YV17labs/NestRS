//! `nestrs` CLI suite — drives the built binary against a scratch workspace on
//! disk; [`scaffold`] then compiles what the generators wrote.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod cli;
mod docs;
mod doctor;
mod generate;
#[path = "../harness/generated.rs"]
mod generated;
mod harness;
mod info;
mod lint;
mod new;
mod process;
mod scaffold;
