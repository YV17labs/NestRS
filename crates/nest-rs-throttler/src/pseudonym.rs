//! [`PseudonymStore`] — what a store outside this process counts in: every
//! bucket's subject replaced by its hash under the deployment's encryption key,
//! so the client's address or identity never reaches it.

use std::sync::Arc;

use anyhow::Context as _;
use async_trait::async_trait;
use nest_rs_encryption::{Encrypter, Purpose, purpose};

use crate::error::ThrottlerStoreError;
use crate::store::{Decision, ThrottlerStore};
use crate::throttle::Throttle;

const SUBJECT: Purpose = purpose!("nestrs:throttler:subject");

/// How many hexadecimal digits of the hash a pseudonym keeps: 128 bits, which
/// no two of a store's subjects share by chance.
const PSEUDONYM_DIGITS: usize = 32;

/// A [`ThrottlerStore`] whose counters leave this process, handed pseudonyms.
pub(crate) struct PseudonymStore {
    inner: Arc<dyn ThrottlerStore>,
    encrypter: Encrypter,
}

impl PseudonymStore {
    /// The store a guard counts in: `store` itself when its counters never
    /// leave this process, otherwise `store` behind `encrypter`'s hashes, which
    /// it cannot run without.
    pub(crate) fn wrap(
        store: Arc<dyn ThrottlerStore>,
        encrypter: Encrypter,
    ) -> anyhow::Result<Arc<dyn ThrottlerStore>> {
        if store.in_process() {
            return Ok(store);
        }
        encrypter.require_key().with_context(|| {
            format!(
                "`{}` keeps the rate limiter's counters outside this process, so it counts each \
                 bucket under a keyed hash of its subject, never the client's address or identity",
                store.name(),
            )
        })?;
        Ok(Arc::new(Self {
            inner: store,
            encrypter,
        }))
    }
}

#[async_trait]
impl ThrottlerStore for PseudonymStore {
    async fn hit(&self, key: &str, limit: Throttle) -> Result<Decision, ThrottlerStoreError> {
        let mut pseudonym = self
            .encrypter
            .keyed_hash(SUBJECT, &[], key)
            .map_err(ThrottlerStoreError::new)?;
        pseudonym.truncate(PSEUDONYM_DIGITS);
        self.inner.hit(&pseudonym, limit).await
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemoryThrottlerStore;

    #[test]
    fn an_in_process_store_is_counted_in_as_it_is() {
        let store: Arc<dyn ThrottlerStore> = Arc::new(InMemoryThrottlerStore::new());
        let wrapped =
            PseudonymStore::wrap(Arc::clone(&store), Encrypter::default()).expect("needs no key");
        assert!(Arc::ptr_eq(&store, &wrapped));
    }
}
