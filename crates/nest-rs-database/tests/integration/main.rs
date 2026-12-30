//! Integration suite for `nest-rs-database`: the unit-of-work port through
//! `run_unit`, against bindings written here the way a driver writes one, and
//! the pool of the framework's own ORM against a Postgres in process.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod asked_columns;
mod condition;
mod dialer;
mod difference;
mod direct_dialer;
mod engines;
mod entity;
mod entity_proof;
mod field;
mod insert;
mod inventory;
mod json_path;
mod lease;
mod leftover;
mod literal;
mod module;
#[path = "../harness/on_pool.rs"]
mod on_pool;
mod order;
mod outbox;
mod pool;
mod postgres_peer;
mod reference;
mod relation;
mod resilience;
mod still_clock;
mod stored_as;
mod table;
mod text;
mod unique_key;
mod unit;
mod unit_of_work;
mod update;
mod value;
