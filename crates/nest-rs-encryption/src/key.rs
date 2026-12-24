//! [`EncryptionKey`] — one key a deployment encrypts under, named by its hash.

use std::borrow::Cow;
use std::fmt;

use aws_lc_rs::digest::{SHA256, digest};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use nest_rs_config::FromSetting;
use nest_rs_core::Secret;

/// How many bytes of a key's SHA-256 name it.
const ID_BYTES: usize = 8;

/// 32 random bytes a deployment encrypts under. Its `Debug` prints its id alone.
#[derive(Clone)]
pub struct EncryptionKey {
    id: String,
    bytes: Secret<[u8; 32]>,
}

impl EncryptionKey {
    /// The key holding `bytes`, drawn from a secure random source.
    pub fn new(bytes: [u8; 32]) -> Self {
        let digest = digest(&SHA256, &bytes);
        let mut id = [0; ID_BYTES * 2];
        Self {
            id: nest_rs_core::__private::hex(&digest.as_ref()[..ID_BYTES], &mut id).to_owned(),
            bytes: Secret::new(bytes),
        }
    }

    /// What every value encrypted under this key names it by: the first 8 bytes
    /// of its SHA-256, in hexadecimal.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.bytes.expose_secret()
    }

    /// Whether `text` could be an id, so a line may say it.
    pub(crate) fn is_id(text: &str) -> bool {
        text.len() == ID_BYTES * 2 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }
}

impl fmt::Debug for EncryptionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("EncryptionKey").field(&self.id).finish()
    }
}

impl FromSetting for EncryptionKey {
    fn from_setting(text: &str) -> Result<Self, Cow<'static, str>> {
        STANDARD
            .decode(text.trim())
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .map(Self::new)
            .ok_or("is not 32 bytes in base64; `openssl rand -base64 32` prints one".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEVENS: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

    #[test]
    fn the_id_is_the_start_of_what_sha256sum_prints_of_the_key() {
        let key = EncryptionKey::new([7; 32]);
        assert_eq!(key.id(), "4bb06f8e4e3a7715");
        assert!(EncryptionKey::is_id(key.id()));
        for text in [
            "",
            "4bb06f8e4e3a771",
            "4BB06F8E4E3A7715",
            "4bb06f8e4e3a77150",
            "4bb06f8e4e3a771g",
        ] {
            assert!(!EncryptionKey::is_id(text), "{text}");
        }
    }

    #[test]
    fn a_key_reads_in_base64_whatever_surrounds_it() {
        for text in [
            SEVENS.to_owned(),
            format!(" {SEVENS}\n"),
            format!("{SEVENS}\r\n"),
        ] {
            let key = EncryptionKey::from_setting(&text).expect("a key");
            assert_eq!(key.bytes(), [7; 32]);
        }
    }

    #[test]
    fn what_is_not_32_bytes_in_base64_is_refused_unquoted() {
        for text in [
            STANDARD.encode([7; 31]),
            STANDARD.encode([7; 33]),
            "07".repeat(32),
            "marked".to_owned(),
            String::new(),
        ] {
            let refused = EncryptionKey::from_setting(&text).expect_err("no key");
            assert_eq!(
                refused,
                "is not 32 bytes in base64; `openssl rand -base64 32` prints one"
            );
        }
    }

    #[test]
    fn debug_prints_the_id_alone() {
        assert_eq!(
            format!("{:?}", EncryptionKey::new([7; 32])),
            r#"EncryptionKey("4bb06f8e4e3a7715")"#
        );
    }
}
