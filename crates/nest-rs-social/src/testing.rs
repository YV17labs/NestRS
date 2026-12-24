//! The keys this crate's in-file tests keep a flow under.

use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey};

pub(crate) fn ring() -> EncryptionConfig {
    EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..EncryptionConfig::default()
    }
}

pub(crate) fn encrypter() -> Encrypter {
    Encrypter::new(&ring())
}
