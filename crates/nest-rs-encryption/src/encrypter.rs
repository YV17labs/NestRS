//! [`Encrypter`] — the one way a value is encrypted, read back or hashed under
//! a deployment's keys.

use std::fmt::{self, Display};
use std::sync::Arc;

use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
use aws_lc_rs::error::Unspecified;
use aws_lc_rs::{hkdf, hmac, rand};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nest_rs_config::ConfigModule;
use nest_rs_core::__private::{hex, reveal_secrets};
use nest_rs_core::{Container, DecodeError};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::purpose::refuse_shared;
use crate::{EncryptionConfig, EncryptionError, EncryptionKey, Purpose};

/// The construction a stored text is read by. Another construction is another
/// version, never an algorithm read off the text (RFC 8725 §3.1).
const VERSION: &str = "v1";

/// What a derived key is for, first in its `info`.
const CIPHER: &str = "A256GCM";
const HASH: &str = "HS256";

/// The random bytes each value's key is derived under, stored beside it, so no
/// caller counts the uses of one key (SP 800-38D §8.3).
const SALT_LEN: usize = 12;

/// Encrypts what an app stores, reads it back, and hashes what it looks up,
/// under a deployment's keys ([`EncryptionConfig`]).
///
/// The [`Purpose`] says what a value is and the context what it belongs to: read
/// for another purpose or beside another row, it does not decrypt.
///
/// ```
/// use nest_rs_core::Secret;
/// use nest_rs_encryption::{EncryptionConfig, EncryptionKey, Encrypter, Purpose, purpose};
///
/// const IBAN: Purpose = purpose!("accounts:iban");
///
/// # let config = EncryptionConfig { key: Some(EncryptionKey::new([7; 32])), ..Default::default() };
/// # let encrypter = Encrypter::new(&config);
/// let iban = Secret::from("FR7630006000011234567890189");
/// let stored = encrypter.encrypt(IBAN, &[&"account-1"], &iban)?;
/// let read: Secret<String> = encrypter.decrypt(IBAN, &[&"account-1"], &stored)?;
/// assert_eq!(read, iban);
/// assert!(encrypter.decrypt::<Secret<String>>(IBAN, &[&"account-2"], &stored).is_err());
/// # Ok::<_, nest_rs_encryption::EncryptionError>(())
/// ```
///
/// A value is written as JSON, a [`Secret`](nest_rs_core::Secret) in it as what
/// it holds. A context part is bound by its `Display`, which must not change
/// while a value bound to it is stored.
#[derive(Clone, Default)]
pub struct Encrypter {
    /// The current key first when one is set, then the previous ones.
    keys: Arc<[RingKey]>,
    /// Which of `keys` encrypts and hashes, where one may.
    current: Option<usize>,
}

/// A key as it is used: it derives others, and encrypts and hashes nothing.
struct RingKey {
    id: String,
    root: hkdf::Prk,
}

impl RingKey {
    fn of(key: &EncryptionKey) -> Self {
        Self {
            id: key.id().to_owned(),
            root: hkdf::Salt::new(hkdf::HKDF_SHA256, &[0; 32]).extract(key.bytes()),
        }
    }

    fn cipher(&self, bound: &Bound<'_>, salt: &[u8]) -> Result<RandomizedNonceKey, Unspecified> {
        let mut key = [0; 32];
        self.root
            .expand(&[&bound.info(CIPHER, Some(salt))], &AES_256_GCM)?
            .fill(&mut key)?;
        RandomizedNonceKey::new(&AES_256_GCM, &key)
    }

    fn hash(&self, bound: &Bound<'_>, value: &[u8]) -> Result<String, Unspecified> {
        let info = bound.info(HASH, None);
        let info = [info.as_slice()];
        let key = hmac::Key::from(self.root.expand(&info, hmac::HMAC_SHA256)?);
        Ok(hex(hmac::sign(&key, value).as_ref(), &mut [0; 64]).to_owned())
    }
}

/// What a derived key serves.
struct Bound<'a> {
    purpose: Purpose,
    context: &'a [&'a dyn Display],
}

impl Bound<'_> {
    /// HKDF's `info`: each part behind its length on 32 bits, so no two lists
    /// of parts read alike.
    fn info(&self, algorithm: &str, salt: Option<&[u8]>) -> Vec<u8> {
        let mut info = Vec::new();
        let mut part = |bytes: &[u8]| {
            info.extend((bytes.len() as u32).to_be_bytes());
            info.extend(bytes);
        };
        part(algorithm.as_bytes());
        part(self.purpose.0.as_bytes());
        for bound in self.context {
            part(bound.to_string().as_bytes());
        }
        if let Some(salt) = salt {
            part(salt);
        }
        info
    }
}

impl nest_rs_core::ProviderResidency for Encrypter {
    const SINGLETON: bool = true;
}

impl Encrypter {
    /// An encrypter under `config`'s keys, as a test makes one.
    pub fn new(config: &EncryptionConfig) -> Self {
        Self {
            keys: config
                .key
                .iter()
                .chain(&config.previous_keys)
                .map(RingKey::of)
                .collect(),
            current: config.key.as_ref().map(|_| 0),
        }
    }

    /// The encrypter a module's factory makes over the keys this boot resolved,
    /// refusing a [`Purpose`] declared at two places. It may hold no key: a
    /// module that cannot run without one asks
    /// [`require_key`](Self::require_key).
    pub fn of(container: &Container) -> anyhow::Result<Self> {
        refuse_shared()?;
        let config = ConfigModule::resolved::<EncryptionConfig>(container)?;
        Ok(Self::new(&config))
    }

    /// Refuses with [`EncryptionError::NoKey`] where no key encrypts.
    pub fn require_key(&self) -> Result<(), EncryptionError> {
        self.current().map(|_| ())
    }

    /// The same keys, encrypting under the one `stored` names: for what rests
    /// beside `stored` and is read by whoever reads it.
    pub fn with_key_of(&self, stored: &str) -> Result<Self, EncryptionError> {
        let (current, _) = self.named(stored)?;
        Ok(Self {
            keys: Arc::clone(&self.keys),
            current: Some(current),
        })
    }

    /// `value` encrypted for `purpose` and bound to `context`, as the text to
    /// store, `v1.<key id>.<base64url>`. Two calls answer two texts.
    pub fn encrypt<T: Serialize + ?Sized>(
        &self,
        purpose: Purpose,
        context: &[&dyn Display],
        value: &T,
    ) -> Result<String, EncryptionError> {
        let key = self.current()?;
        let (json, _) = reveal_secrets(|| serde_json::to_vec(value));
        let mut sealed =
            json.map_err(|error| EncryptionError::Serialize(DecodeError::new(&error)))?;
        let mut salt = [0; SALT_LEN];
        let nonce = rand::fill(&mut salt)
            .and_then(|()| key.cipher(&Bound { purpose, context }, &salt))
            .and_then(|cipher| cipher.seal_in_place_append_tag(Aad::empty(), &mut sealed))
            .map_err(|Unspecified| EncryptionError::Encrypt)?;
        let stored = [&salt[..], nonce.as_ref(), &sealed].concat();
        Ok(format!(
            "{VERSION}.{}.{}",
            key.id,
            URL_SAFE_NO_PAD.encode(stored)
        ))
    }

    /// The value `stored` holds, read with the key it names, where `purpose` and
    /// `context` are the ones it was encrypted under.
    pub fn decrypt<T: DeserializeOwned>(
        &self,
        purpose: Purpose,
        context: &[&dyn Display],
        stored: &str,
    ) -> Result<T, EncryptionError> {
        let (key, sealed) = self.named(stored)?;
        let mut sealed = URL_SAFE_NO_PAD.decode(sealed).unwrap_or_default();
        let clear = sealed
            .split_at_mut_checked(SALT_LEN)
            .and_then(|(salt, sealed)| {
                let (nonce, sealed) = sealed.split_at_mut_checked(NONCE_LEN)?;
                let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
                let cipher = self.keys[key]
                    .cipher(&Bound { purpose, context }, salt)
                    .ok()?;
                cipher.open_in_place(nonce, Aad::empty(), sealed).ok()
            })
            .ok_or(EncryptionError::Decrypt)?;
        serde_json::from_slice(clear)
            .map_err(|error| EncryptionError::Serialize(DecodeError::new(&error)))
    }

    /// `value` hashed under the current key (HMAC-SHA-256), in lowercase
    /// hexadecimal: what is looked up or counted and never read. A rotation
    /// changes it; a lookup compares with [`keyed_hashes`](Self::keyed_hashes).
    pub fn keyed_hash(
        &self,
        purpose: Purpose,
        context: &[&dyn Display],
        value: impl AsRef<[u8]>,
    ) -> Result<String, EncryptionError> {
        self.current()?
            .hash(&Bound { purpose, context }, value.as_ref())
            .map_err(|Unspecified| EncryptionError::Encrypt)
    }

    /// `value` hashed under every key held, the current one's first, so a row
    /// hashed before a rotation is still found. Without a current key it fails,
    /// as [`keyed_hash`](Self::keyed_hash) does, even where previous ones are
    /// held: a row hashed under the missing key would read as no row.
    pub fn keyed_hashes(
        &self,
        purpose: Purpose,
        context: &[&dyn Display],
        value: impl AsRef<[u8]>,
    ) -> Result<Vec<String>, EncryptionError> {
        self.require_key()?;
        self.keys
            .iter()
            .map(|key| key.hash(&Bound { purpose, context }, value.as_ref()))
            .collect::<Result<_, _>>()
            .map_err(|Unspecified| EncryptionError::Encrypt)
    }

    fn current(&self) -> Result<&RingKey, EncryptionError> {
        self.current
            .map(|current| &self.keys[current])
            .ok_or(EncryptionError::NoKey)
    }

    /// The place of the key `stored` names, and what it encrypted.
    fn named<'s>(&self, stored: &'s str) -> Result<(usize, &'s str), EncryptionError> {
        let (id, sealed) = stored
            .strip_prefix(VERSION)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.split_once('.'))
            .filter(|(id, _)| EncryptionKey::is_id(id))
            .ok_or(EncryptionError::Decrypt)?;
        match self.keys.iter().position(|key| key.id == id) {
            Some(key) => Ok((key, sealed)),
            None => Err(EncryptionError::UnknownKey {
                key_id: id.to_owned(),
                held: self.keys.iter().map(|key| key.id.clone()).collect(),
            }),
        }
    }
}

impl fmt::Debug for Encrypter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.keys.iter().map(|key| &key.id))
            .finish()
    }
}
