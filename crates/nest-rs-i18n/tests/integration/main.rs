//! Integration tests mirroring `src/`: the app's languages, over crates standing for
//! an app's own. A sentence is said in `nest-rs-i18n-fixture`, a crate holding files.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

#[cfg(feature = "http")]
mod http;
mod module;
