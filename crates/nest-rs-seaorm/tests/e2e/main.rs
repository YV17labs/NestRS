//! `nest-rs-seaorm`'s suite against the dev container's Postgres: every test
//! here needs the database, at 18 or later, whose `RETURNING old` tells an
//! upsert's insert from its update. What the decorators emit runs in process, in
//! `tests/integration`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod harness;

#[cfg(feature = "graphql")]
#[path = "../harness/always_authenticated.rs"]
mod always_authenticated;
mod atomic;
mod create;
mod database;
mod error;
mod events;
mod executor;
#[cfg(feature = "graphql")]
mod graphql;
mod http;
mod indicator;
mod lazy;
mod lifecycle_hooks;
mod mcp;
mod module;
mod mutual_tls;
#[cfg(feature = "graphql")]
mod out_of_scope_write;
mod public_visitor;
mod queue;
mod readable;
mod relational_authz;
mod repo;
mod resilience;
mod schedule;
mod scope;
mod search_path;
mod select;
mod service;
mod soft_delete;
mod statements;
#[path = "../harness/system_store.rs"]
mod system_store;
mod unique_key;
mod unit;
mod waited_write;
mod worker;
mod ws;

/// The principal the suite's authentication stand-ins attach: a caller with no
/// identity of its own.
#[derive(Clone, Debug, Default)]
pub struct Anyone;

impl nest_rs_core::AmbientValue for Anyone {}

impl nest_rs_authn::PrincipalIdentity for Anyone {
    fn actor_id(&self) -> Option<String> {
        None
    }
}
