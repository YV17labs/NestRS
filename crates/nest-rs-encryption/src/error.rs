//! [`EncryptionError`] — why a value was not encrypted, read back or hashed.

use nest_rs_config::Namespaced as _;
use nest_rs_core::{DecodeError, Problem, ToProblem};

use crate::EncryptionConfig;

/// Why an [`Encrypter`](crate::Encrypter) did not encrypt, read back or hash a
/// value. None quotes the value or the text stored, and a client reads an opaque
/// `500`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EncryptionError {
    /// The deployment set no key to encrypt under, or previous ones alone.
    #[error(
        "no encryption key is set: set {} to 32 random bytes in base64, as `openssl rand \
         -base64 32` prints, the same in every process that writes or reads what it encrypts",
        EncryptionConfig::KEY.spellings(EncryptionConfig::NAMESPACE)
    )]
    NoKey,
    /// The value names a key this process does not hold.
    #[error(
        "the value is encrypted under key {key_id}, which this process does not hold (it holds \
         {}): add that key to {}",
        listed(.held),
        EncryptionConfig::PREVIOUS_KEYS.spellings(EncryptionConfig::NAMESPACE)
    )]
    UnknownKey {
        /// The id the value names.
        key_id: String,
        /// The ids of the keys held, the current one's first.
        held: Vec<String>,
    },
    /// The value did not convert to JSON, or what was read is no such value.
    #[error("failed to convert the encrypted value to or from JSON")]
    Serialize(#[source] DecodeError),
    /// The cipher refused, which no value causes.
    #[error("the value could not be encrypted or hashed")]
    Encrypt,
    /// The text is not what was encrypted for this purpose and this context.
    #[error(
        "the value does not decrypt: it was altered, or encrypted for another purpose or another \
         place"
    )]
    Decrypt,
}

fn listed(ids: &[String]) -> String {
    if ids.is_empty() {
        "none".to_owned()
    } else {
        ids.join(", ")
    }
}

/// Nothing a client may read: the opaque answer, on every edge.
impl ToProblem for EncryptionError {
    fn to_problem(&self) -> Option<Problem> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_is_told_nothing_of_any() {
        let json = serde_json::from_str::<u8>("{}").expect_err("no number");
        for refused in [
            EncryptionError::NoKey,
            EncryptionError::UnknownKey {
                key_id: "4bb06f8e4e3a7715".to_owned(),
                held: Vec::new(),
            },
            EncryptionError::Serialize(DecodeError::new(&json)),
            EncryptionError::Encrypt,
            EncryptionError::Decrypt,
        ] {
            assert!(refused.to_problem().is_none(), "{refused}");
        }
    }
}
