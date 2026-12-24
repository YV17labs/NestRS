//! Integration tests mirroring `src/`; `key`, `purpose` and `error` carry their
//! own unit tests.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

mod config;
mod encrypter;
mod module;

use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey, Purpose, purpose};

/// The suite's own purpose, declared once as an app declares its own.
pub(crate) const IBAN: Purpose = purpose!("accounts:iban");
pub(crate) const CARD: Purpose = purpose!("accounts:card");

/// A key named by one byte, so a test says which it means.
pub(crate) fn key(byte: u8) -> EncryptionKey {
    EncryptionKey::new([byte; 32])
}

/// The ring encrypting under `current`, still reading `previous`.
pub(crate) fn ring(current: Option<u8>, previous: &[u8]) -> EncryptionConfig {
    EncryptionConfig {
        key: current.map(key),
        previous_keys: previous.iter().copied().map(key).collect(),
    }
}

pub(crate) fn encrypter(current: u8, previous: &[u8]) -> Encrypter {
    Encrypter::new(&ring(Some(current), previous))
}

/// `byte`'s key as a deployment writes it.
pub(crate) fn in_base64(byte: u8) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode([byte; 32])
}
