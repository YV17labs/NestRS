//! `migrate` as a process against the suite's Postgres, each test on a database of its
//! own.

#![allow(
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::panic,
    clippy::print_stdout,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

#[path = "../harness/child.rs"]
mod child;
mod lab;
mod migrations;
mod relay;
mod testing;
