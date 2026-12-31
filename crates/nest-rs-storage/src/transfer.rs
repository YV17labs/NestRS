//! A download's body: bounded by its stall while its reader waits, never by its
//! size, and resumed from where it stopped, however long it runs.
//!
//! The bound is this crate's, not reqwest's: its read timeout keeps running
//! between two reads of a body, so it cuts a reader that pauses.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt};
use object_store::path::Path;
use object_store::{GetOptions, GetRange, GetResult};

use crate::client::bounded;
use crate::config::StorageConfig;
use crate::error::{Result, StorageError};
use crate::store::Store;

/// The object at `path` from the answer `first` the store gave, read within
/// `read_timeout` per wait for its next bytes.
///
/// A body that stalls or breaks is resumed with a ranged `GET` of what is still
/// owed, fenced on the object's `ETag` so a version written since is refused;
/// a resumed body that stops before its first byte fails the download.
pub(crate) fn download(
    store: Arc<Store>,
    path: Path,
    first: GetResult,
    read_timeout: Duration,
    operation_timeout: Duration,
) -> impl Stream<Item = Result<Bytes>> + Send + 'static + use<> {
    let transfer = Transfer {
        e_tag: first.meta.e_tag.clone(),
        owed: first.range.clone(),
        body: first.into_stream(),
        store,
        path,
        resumable: true,
        read_timeout,
        operation_timeout,
    };
    futures_util::stream::unfold(
        Some(transfer),
        |transfer| async move { transfer?.next().await },
    )
    .fuse()
}

/// The bytes `range` of the object at `path`, of its version `e_tag` alone.
pub(crate) async fn fenced(
    store: &Store,
    path: &Path,
    range: Range<u64>,
    e_tag: Option<String>,
    operation_timeout: Duration,
) -> object_store::Result<GetResult> {
    let options = GetOptions {
        if_match: e_tag.clone(),
        range: Some(GetRange::Bounded(range)),
        ..GetOptions::default()
    };
    let call = store.objects.get_opts(path, options);
    let answer = bounded(operation_timeout, store.backend, call).await??;
    // Checked here too, as object_store checks its own resumes: a store that
    // ignores `If-Match` would hand over another version's bytes.
    if answer.meta.e_tag != e_tag {
        return Err(object_store::Error::Precondition {
            path: path.to_string(),
            source: Box::new(std::io::Error::other(
                "the object changed while it was read, so another version's bytes are not taken \
                 for its own",
            )),
        });
    }
    Ok(answer)
}

/// One download in flight.
struct Transfer {
    store: Arc<Store>,
    path: Path,
    /// The version every resumed request is fenced on.
    e_tag: Option<String>,
    /// The bytes not yet read, as offsets into the object.
    owed: Range<u64>,
    body: BoxStream<'static, object_store::Result<Bytes>>,
    /// Whether a body stopping now is resumed: the first body always, a
    /// resumed one once it sent a byte.
    resumable: bool,
    read_timeout: Duration,
    operation_timeout: Duration,
}

impl Transfer {
    /// The next chunk, and the transfer still owing more — `None` once the
    /// object is read or the download failed.
    async fn next(mut self) -> Option<(Result<Bytes>, Option<Self>)> {
        loop {
            let stopped = match tokio::time::timeout(self.read_timeout, self.body.next()).await {
                Ok(Some(Ok(chunk))) => {
                    self.owed.start += chunk.len() as u64;
                    self.resumable = true;
                    return Some((Ok(chunk), Some(self)));
                }
                Ok(None) => return None,
                Err(_) if self.owed.is_empty() => return None,
                Ok(Some(Err(error))) => error,
                Err(_) => stalled(self.read_timeout, self.store.backend),
            };
            if let Err(error) = self.resume(stopped).await {
                return Some((Err(StorageError::download(&self.store.shown, &error)), None));
            }
        }
    }

    /// Replace a body that stopped on `stopped` with the store's answer for what is
    /// still owed — or end the download on `stopped` when a resumed body
    /// stopped before its first byte, or no `ETag` fences a resume.
    async fn resume(&mut self, stopped: object_store::Error) -> object_store::Result<()> {
        let (true, Some(e_tag)) = (self.resumable, self.e_tag.clone()) else {
            return Err(stopped);
        };
        tracing::warn!(
            target: crate::TARGET,
            store = %self.store.shown,
            error = %nest_rs_core::error_message(&stopped),
            "download resumed where its body stopped",
        );
        let answer = fenced(
            &self.store,
            &self.path,
            self.owed.clone(),
            Some(e_tag),
            self.operation_timeout,
        )
        .await?;
        self.body = answer.into_stream();
        self.resumable = false;
        Ok(())
    }
}

/// The error a download ends on when its body stays silent past the read
/// bound, naming the bound and what sets it.
fn stalled(read_timeout: Duration, backend: &'static str) -> object_store::Error {
    object_store::Error::Generic {
        store: backend,
        source: Box::new(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!(
                "the download sent nothing for {read_timeout:?} while it was read — the bound {} \
                 sets",
                StorageConfig::READ_TIMEOUT.var("storage"),
            ),
        )),
    }
}

#[cfg(test)]
mod tests {
    use futures_util::stream::BoxStream;
    use object_store::memory::InMemory;
    use object_store::{
        CopyOptions, GetResultPayload, ListResult, MultipartUpload, ObjectMeta, ObjectStore,
        ObjectStoreExt, PutMultipartOptions, PutOptions, PutPayload, PutResult,
    };

    use super::*;

    /// A store honouring ranges and ignoring `If-Match`, as an S3-compatible
    /// server may.
    #[derive(Debug)]
    struct FenceIgnoring(InMemory);

    impl std::fmt::Display for FenceIgnoring {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("FenceIgnoring")
        }
    }

    #[async_trait::async_trait]
    impl ObjectStore for FenceIgnoring {
        async fn put_opts(
            &self,
            location: &Path,
            payload: PutPayload,
            opts: PutOptions,
        ) -> object_store::Result<PutResult> {
            self.0.put_opts(location, payload, opts).await
        }

        async fn put_multipart_opts(
            &self,
            location: &Path,
            opts: PutMultipartOptions,
        ) -> object_store::Result<Box<dyn MultipartUpload>> {
            self.0.put_multipart_opts(location, opts).await
        }

        async fn get_opts(
            &self,
            location: &Path,
            options: GetOptions,
        ) -> object_store::Result<GetResult> {
            let options = GetOptions {
                if_match: None,
                ..options
            };
            self.0.get_opts(location, options).await
        }

        fn delete_stream(
            &self,
            locations: BoxStream<'static, object_store::Result<Path>>,
        ) -> BoxStream<'static, object_store::Result<Path>> {
            self.0.delete_stream(locations)
        }

        fn list(
            &self,
            prefix: Option<&Path>,
        ) -> BoxStream<'static, object_store::Result<ObjectMeta>> {
            self.0.list(prefix)
        }

        async fn list_with_delimiter(
            &self,
            prefix: Option<&Path>,
        ) -> object_store::Result<ListResult> {
            self.0.list_with_delimiter(prefix).await
        }

        async fn copy_opts(
            &self,
            from: &Path,
            to: &Path,
            options: CopyOptions,
        ) -> object_store::Result<()> {
            self.0.copy_opts(from, to, options).await
        }
    }

    /// What a download of `key` ends on, its first answer's body yielding `body`
    /// and a version written while it is read answering the resume.
    async fn refused_by_a_version_written_since(
        key: &str,
        body: Vec<object_store::Result<Bytes>>,
    ) -> StorageError {
        let store = Arc::new(FenceIgnoring(InMemory::new()));
        let path = Path::from(key);
        store
            .put(&path, PutPayload::from(vec![1_u8; 100]))
            .await
            .expect("the first version");
        let GetResult {
            meta,
            range,
            attributes,
            extensions,
            ..
        } = store.get(&path).await.expect("the first answer");
        let first = GetResult {
            payload: GetResultPayload::Stream(futures_util::stream::iter(body).boxed()),
            meta,
            range,
            attributes,
            extensions,
        };
        store
            .put(&path, PutPayload::from(vec![2_u8; 100]))
            .await
            .expect("a version written while the first is read");

        let read: Vec<Result<Bytes>> = download(
            Arc::new(Store::over(store)),
            path,
            first,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
        .collect()
        .await;
        read.into_iter()
            .find_map(std::result::Result::err)
            .expect("the rest of another version is refused")
    }

    /// A body breaking under a key that holds a user's input: neither the line
    /// saying the resume nor the download's failure quotes it, or the URI.
    #[tokio::test]
    async fn a_resumed_download_says_nothing_of_its_key() {
        let logs = nest_rs_testing::LogCapture::install();
        let key = "users/zzqx-ada/avatar.png";
        let refused = refused_by_a_version_written_since(
            key,
            vec![Err(object_store::Error::Generic {
                store: "test",
                source: format!("Error performing GET https://s3/bucket/{key}").into(),
            })],
        )
        .await;
        let printed = nest_rs_testing::printed(&refused);
        assert!(!printed.contains("zzqx"), "{printed}");
        let resumed = logs.expect_one(crate::TARGET, "download resumed where its body stopped");
        assert_eq!(resumed.field("store").as_deref(), Some("memory:///"));
        assert!(!resumed.quotes("zzqx"), "{:?}", resumed.fields);
    }

    #[tokio::test]
    async fn a_resume_answered_from_a_version_written_since_is_refused_not_spliced() {
        let refused = refused_by_a_version_written_since(
            "k",
            vec![
                Ok(Bytes::from(vec![1_u8; 10])),
                Err(object_store::Error::Generic {
                    store: "test",
                    source: "the connection broke".into(),
                }),
            ],
        )
        .await;
        let chain = nest_rs_core::error_message(&refused);
        assert!(chain.contains("changed while it was read"), "{chain}");
    }
}
