//! `draft` as a process, against the suite's Postgres: what it reads is what this binary links, so
//! the binary is its own.

#![allow(
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::panic,
    clippy::print_stdout,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

#[path = "../harness/child.rs"]
#[expect(dead_code, reason = "this suite runs another command")]
mod child;
#[path = "../harness/lab.rs"]
#[expect(dead_code, reason = "the suite of `migrate` asks more of a database")]
mod lab;
mod run;
mod squash;
mod terminal;
