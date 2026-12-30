//! Compile-time witness of macro path hygiene.
//!
//! This crate depends **only** on the `nest-rs` umbrella, so a bare
//! third-party path (`::anyhow`, `::tracing`, …) or a framework crate's own root
//! (`::nest_rs_http`) emitted by any decorator used here fails this crate's
//! compile; its suite pins each decorator's refusals through the umbrella, as a
//! developer meets them. `forbidden_lints` holds the same for a lint a
//! developer forbids: an expansion neither allows nor trips one there.
//!
//! Each witness compiles under its capability's feature alone, mirroring the
//! umbrella's features; the kernel's decorators compile under none. Extend this
//! crate whenever a decorator is added. Emitted derives without a `crate = `
//! override are not exercised: they target the call-site prelude by construction.
//!
//! **The limit:** a witness proves the arms it compiles and no others — a key
//! no witness writes, or a feature combination the matrix does not build, is
//! unproved here.

#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

#[cfg(feature = "authz")]
pub mod capability;
#[cfg(feature = "config")]
pub mod config;
#[cfg(feature = "http")]
pub mod controller;
#[cfg(all(feature = "http", feature = "seaorm"))]
pub mod crud;
#[cfg(feature = "graphql")]
pub mod dataloader;
#[cfg(feature = "http")]
pub mod endpoint;
#[cfg(feature = "seaorm")]
pub mod entity;
pub mod entry;
pub mod forbidden_lints;
#[cfg(feature = "ws")]
pub mod gateway;
#[cfg(feature = "testing")]
pub mod harness;
#[cfg(feature = "health")]
pub mod indicators;
pub mod instance;
pub mod lifecycle;
#[cfg(feature = "events")]
pub mod listener;
#[cfg(feature = "mail")]
pub mod mail;
pub mod module;
pub mod never;
pub mod operator;
pub mod pipeline;
pub mod prelude;
#[cfg(feature = "authn")]
pub mod principal;
#[cfg(feature = "queue")]
pub mod processor;
#[cfg(all(feature = "queue", feature = "testing"))]
pub mod queue_kit;
#[cfg(feature = "redis-health")]
pub mod redis_health;
#[cfg(feature = "redis-queue")]
pub mod redis_queue;
#[cfg(feature = "redis-schedule")]
pub mod redis_schedule;
#[cfg(feature = "redis-throttler")]
pub mod redis_throttler;
#[cfg(feature = "resilience")]
pub mod resilient;
#[cfg(feature = "graphql")]
pub mod resolver;
#[cfg(feature = "seaorm-schedule")]
pub mod seaorm_schedule;
#[cfg(feature = "i18n")]
pub mod sentence;
#[cfg(feature = "authn")]
pub mod strategy;
#[cfg(feature = "schedule")]
pub mod tasks;
#[cfg(feature = "mcp")]
pub mod tool;
pub mod wire_enum;
