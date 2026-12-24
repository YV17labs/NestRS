//! [`EncryptionConfig`] — a deployment's keys, populated from
//! `<PREFIX>_ENCRYPTION__*`.

use nest_rs_config::config;

use crate::EncryptionKey;

/// The keys a deployment encrypts what it stores under, the same in every
/// process that writes or reads it, set through `<PREFIX>_ENCRYPTION__*` or
/// pinned through [`EncryptionModule::for_root`](crate::EncryptionModule::for_root).
#[config(namespace = "encryption")]
#[derive(Clone, Debug, Default)]
pub struct EncryptionConfig {
    /// The key everything new is encrypted under, `<PREFIX>_ENCRYPTION__KEY`: 32
    /// random bytes in base64.
    pub key: Option<EncryptionKey>,
    /// The keys still read, `<PREFIX>_ENCRYPTION__PREVIOUS_KEYS`, separated by
    /// commas.
    pub previous_keys: Vec<EncryptionKey>,
}
