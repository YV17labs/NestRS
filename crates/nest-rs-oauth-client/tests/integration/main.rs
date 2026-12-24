//! Integration suite for `nest-rs-oauth-client` — the crate's public API in
//! process, no DB and no network. Paths mirror `src/`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod client;
mod config;
mod module;
mod redirect;
mod token_endpoint;

use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey};

/// The keys the app this suite's client signs in for keeps a flow under.
pub fn ring() -> EncryptionConfig {
    EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..EncryptionConfig::default()
    }
}

/// [`ring`], as a client is handed it.
pub fn encrypter() -> Encrypter {
    Encrypter::new(&ring())
}
