//! The queued send on the services that hold it — Postgres keeping what a unit
//! pushed, Valkey the job it became — and a mail server of the suite's own.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod queue;
#[path = "../harness/smtp_peer.rs"]
#[expect(
    dead_code,
    reason = "what the peer scripts, the in-process suite's session tests read"
)]
mod smtp_peer;
