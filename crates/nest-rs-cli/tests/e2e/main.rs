//! `nestrs` CLI suite against the dev container's Postgres, Valkey and store: what the
//! generators write, run as a developer runs it — the tutorial replayed from
//! its pages, its suite passing on those live services, the generated `migrate` binary, run as a
//! container runs it on a database of the test's own, and a migration drafted from entities
//! or squashed from a list.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod app;
mod draft;
#[path = "../harness/generated.rs"]
mod generated;
mod migration;
mod scaffold;
mod squash;
