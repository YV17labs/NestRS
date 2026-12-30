//! The pool of the framework's own ORM against the suite's Postgres, over TLS
//! alone.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod column_size;
mod decimal;
mod dialer;
mod direct_dialer;
mod engines;
mod entity_proof;
mod field;
mod harness;
mod insert;
mod json_path;
mod lease;
mod module;
#[path = "../harness/on_pool.rs"]
mod on_pool;
mod row_reader;
mod system_unit;
mod unique_key;
mod unit_of_work;
mod update;
