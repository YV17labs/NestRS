use std::error::Error;
use std::pin::pin;

use futures_util::TryStreamExt as _;
use nest_rs_core::{ContainerBuilder, async_trait};
use nest_rs_mail::__private::StoredFiles;

use crate::{Storage, StorageError};

/// `builder` with the client it holds, a test's own included, as what the app's mailers
/// read their files from.
pub(crate) fn bind(builder: ContainerBuilder) -> ContainerBuilder {
    match builder.snapshot().get::<Storage>() {
        Some(storage) => builder.provide_dyn::<dyn StoredFiles>(storage),
        None => builder,
    }
}

#[async_trait]
impl StoredFiles for Storage {
    async fn read(
        &self,
        key: &str,
        most: usize,
    ) -> Result<Option<Vec<u8>>, Box<dyn Error + Send + Sync>> {
        let stored = match self.get_stream(key).await {
            Ok(stored) => stored,
            // An empty key names no object either.
            Err(StorageError::NotFound { .. } | StorageError::InvalidArgument { .. }) => {
                return Ok(None);
            }
            Err(failed) => return Err(failed.into()),
        };
        let mut stored = pin!(stored);
        let mut content = Vec::new();
        while content.len() <= most
            && let Some(chunk) = stored.try_next().await?
        {
            content.extend_from_slice(&chunk);
        }
        Ok(Some(content))
    }
}
