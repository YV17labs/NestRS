use std::any::TypeId;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::{Bytes, BytesMut};
use http::Method;
use http::header::{HeaderName, HeaderValue};
use nest_rs_config::ConfigModule;
use nest_rs_core::__private::{SIGNATURE_LEN, file_too_large, file_type, file_type_refused};
use nest_rs_core::{
    Budget, ContainerBuilder, Discoverable, ProviderResidency, TaskContext, Upload,
};
use object_store::path::Path;
use object_store::signer::{SignedUrlOptions, Signer};
use object_store::{
    Attribute, GetOptions, GetRange, MultipartUpload, ObjectStoreExt, PutMultipartOptions,
    PutOptions, PutPayload,
};

use crate::config::StorageConfig;
use crate::error::{CallTimedOut, Exchange, Result, SaidFailure, StorageError};
use crate::put::Put;
use crate::signing;
use crate::store::{Store, witnessed};
use crate::transfer::download;

/// Bytes buffered before a multipart part is shipped: S3 requires every part
/// but the last to be at least 5 MiB.
pub const MULTIPART_PART_SIZE: usize = 5 * 1024 * 1024;

/// Under this, a chunk of an upload is copied beside its neighbours.
const GATHERED_BELOW: usize = 4096;

/// The lifetimes a SigV4 presigned URL may carry, signed in whole seconds
/// (`X-Amz-Expires`): S3 refuses a URL past seven days when it is used.
const PRESIGN_LIFETIME: std::ops::RangeInclusive<Duration> =
    Duration::from_secs(1)..=Duration::from_secs(7 * 24 * 60 * 60);

/// The injectable object-store client: the store [`StorageConfig::url`] names,
/// opened over the [`object_store`] backend its scheme picks and proved when
/// it opens.
///
/// Every call waits on the store within [`StorageConfig::operation_timeout`],
/// and a download, while it is read, for its next bytes within
/// [`StorageConfig::read_timeout`]. One given an empty key, the bucket's own address, is
/// refused with [`StorageError::InvalidArgument`].
pub struct Storage {
    config: Arc<StorageConfig>,
    store: Arc<Store>,
}

// Registered by hand rather than by `#[injectable]` for what the decorator
// cannot say: the store opened by `StorageModule`'s factory, and the client's
// budget, held under every net reaching it.
impl Discoverable for Storage {
    fn dependencies() -> Vec<TypeId> {
        vec![TypeId::of::<StorageConfig>()]
    }

    fn dependency_names() -> Vec<&'static str> {
        vec!["StorageConfig"]
    }

    fn injected() -> Vec<TypeId> {
        Self::dependencies()
    }

    fn injected_names() -> Vec<&'static str> {
        Self::dependency_names()
    }

    fn register(builder: ContainerBuilder) -> ContainerBuilder {
        let container = builder.snapshot();
        let config = match ConfigModule::resolved::<StorageConfig>(&container) {
            Ok(config) => config,
            Err(unresolved) => return builder.refuse(unresolved),
        };
        let Some(store) = container.get::<Store>() else {
            return builder.refuse(anyhow::anyhow!(
                "Storage: the object store was not opened — import `StorageModule`, whose \
                 factory opens it"
            ));
        };
        let builder = builder
            .provide(Self { config, store })
            .provide_meta(Budget::of::<Self>(
                "the object store",
                StorageConfig::OPERATION_TIMEOUT.var_or_field("storage"),
                |storage| Some(storage.config.operation_timeout),
            ));
        #[cfg(feature = "mail")]
        let builder = crate::mail::bind(builder);
        builder
    }

    fn __nestrs_register_overridden(builder: ContainerBuilder) -> ContainerBuilder {
        let builder = nest_rs_core::__private::claim_own_override::<Self>(
            builder,
            nest_rs_core::ProviderScope::Singleton,
        );
        #[cfg(feature = "mail")]
        let builder = crate::mail::bind(builder);
        builder
    }
}

impl ProviderResidency for Storage {
    const SINGLETON: bool = true;
}

impl Storage {
    /// Open the store `config` names and prove it: an `s3://` bucket answers a
    /// listing of its prefix within the operation budget, or the client is
    /// refused naming what to change — what the boot does for an app
    /// importing [`StorageModule`](crate::StorageModule).
    pub async fn connect(config: &StorageConfig) -> Result<Self> {
        Ok(Self {
            store: Arc::new(Store::open(config).await?),
            config: Arc::new(config.clone()),
        })
    }

    /// The store's URL, shown without what a URL may carry beside its bucket
    /// and prefix.
    pub fn url(&self) -> &str {
        &self.store.url
    }

    /// Sign a short-lived request for `method` against `key`, binding each of
    /// `headers` — its name, its value on the wire, and the value as written —
    /// to the signature.
    async fn presigned(
        &self,
        method: Method,
        key: &str,
        headers: &[(HeaderName, HeaderValue, &str)],
        expires: Duration,
    ) -> Result<PresignedRequest> {
        let object = object(key)?;
        if !PRESIGN_LIFETIME.contains(&expires) {
            return Err(StorageError::InvalidArgument {
                argument: "expires",
                reason: "is outside what SigV4 signs, 1 second to 7 days",
            });
        }
        let signer = self.store.signer()?;
        let mut options = SignedUrlOptions::new();
        for (name, value, _) in headers {
            options = options.with_signed_header(name.clone(), value.clone());
        }
        let expires = Duration::from_secs(expires.as_secs());
        // SigV4 dates a signature to its second (`X-Amz-Date`): the second read
        // before signing is at or before it, so the URL never lapses before this.
        let own = whole_second(SystemTime::now()) + expires;
        let (url, lapses) = self
            .answered(async {
                let (url, lapses) = signing::lapsing(signer.signed_url_opts(
                    method.clone(),
                    &self.store.rooted(&object),
                    expires,
                    &options,
                ))
                .await;
                url.map(|url| (url, lapses))
            })
            .await
            .map_err(|source| StorageError::Presign {
                method: method.clone(),
                store: self.store.shown.clone(),
                source: SaidFailure::of(&source),
            })?;
        // Nor later than the credentials that signed it, which the store stops
        // accepting at their own expiry.
        let expires_at = lapses.map_or(own, |lapses| own.min(whole_second(lapses)));
        Ok(PresignedRequest {
            url: url.into(),
            method,
            headers: headers
                .iter()
                .map(|(name, _, said)| (name.as_str().to_owned(), (*said).to_owned()))
                .collect(),
            expires_at,
        })
    }

    /// A presigned `PUT` the client uploads its bytes with, directly, binding
    /// what `put` names as [`Put`] says; refuses a `put` breaking [`Put`]'s
    /// rules with [`StorageError::InvalidArgument`].
    ///
    /// `expires` is SigV4's, 1 second to 7 days; a backend that cannot sign —
    /// `memory` — answers [`StorageError::Unsupported`], once `put` and
    /// `expires` are valid.
    pub async fn presign_put(
        &self,
        key: &str,
        put: &Put,
        expires: Duration,
    ) -> Result<PresignedRequest> {
        let headers = put.signed_headers()?;
        self.presigned(Method::PUT, key, &headers, expires).await
    }

    /// A presigned `GET`, for serving a private object on demand.
    ///
    /// `expires` is SigV4's, 1 second to 7 days; a backend that cannot sign —
    /// `memory` — answers [`StorageError::Unsupported`], once `expires` is valid.
    pub async fn presign_get(&self, key: &str, expires: Duration) -> Result<PresignedRequest> {
        self.presigned(Method::GET, key, &[], expires).await
    }

    /// An object's size, content type, cache policy, ETag, last write and user
    /// metadata, `None` if it does not exist yet.
    ///
    /// A value is returned as the store answers it: an RFC 2047 encoded-word,
    /// as a store may keep a value outside ASCII (a presigned `PUT`'s uploader
    /// padding a signed one, [`Put`]), comes back as is, never decoded. Fails
    /// as [`StorageError::Head`] on an object whose user metadata,
    /// `Content-Type` or `Cache-Control` holds bytes outside visible ASCII, which
    /// this client cannot read; a download of it still reads.
    pub async fn head(&self, key: &str) -> Result<Option<ObjectMetadata>> {
        let head = GetOptions::new().with_head(true);
        match self
            .answered(self.store.objects.get_opts(&object(key)?, head))
            .await
        {
            Ok(found) => Ok(Some(ObjectMetadata {
                byte_size: found.meta.size,
                content_type: found
                    .attributes
                    .get(&Attribute::ContentType)
                    .map(|value| value.as_ref().to_owned()),
                cache_control: found
                    .attributes
                    .get(&Attribute::CacheControl)
                    .map(|value| value.as_ref().to_owned()),
                etag: found.meta.e_tag,
                last_modified: found.meta.last_modified.into(),
                user_metadata: found
                    .attributes
                    .iter()
                    .filter_map(|(attribute, value)| match attribute {
                        Attribute::Metadata(name) => {
                            Some((name.to_ascii_lowercase(), value.as_ref().to_owned()))
                        }
                        _ => None,
                    })
                    .collect(),
            })),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(e) => Err(StorageError::Head {
                store: self.store.shown.clone(),
                source: SaidFailure::of(&e),
            }),
        }
    }

    /// The object a client sent to `key` through a
    /// [`presign_put`](Self::presign_put), held to the file `U` declares, as
    /// the route receiving one holds it; `None` if nothing was sent. Call it
    /// before anything reads the object: a presigned `PUT` binds the type its
    /// client writes, and neither the size nor the bytes.
    ///
    /// Its size is read first, then its first bytes, whose type must be one `U`
    /// accepts and the one the object is stored under, since it is served under
    /// that one. What `U` does not take is refused as [`StorageError::Confirm`]
    /// and left stored: the key a client sends back may be another's. The URL
    /// writes the object again until it expires, whatever was confirmed.
    pub async fn confirm<U: Upload>(&self, key: &str) -> Result<Option<ObjectMetadata>> {
        let mut read_again = false;
        let (stored, head) = loop {
            let Some(stored) = self.head(key).await? else {
                return Ok(None);
            };
            if stored.byte_size > U::FILE.max_bytes() as u64 {
                return Err(StorageError::Confirm(file_too_large(&U::FILE)));
            }
            match self.first_bytes(key, &stored).await {
                Ok(head) => break (stored, head),
                // Whoever holds the URL may have replaced or deleted the object since.
                Err(_) if !read_again => read_again = true,
                Err(error) => return Err(error),
            }
        };
        let shown = file_type(&U::FILE, &head).map_err(StorageError::Confirm)?;
        let written = stored.content_type.as_deref().unwrap_or_default();
        let essence = written.split(';').next().unwrap_or_default().trim();
        if !essence.eq_ignore_ascii_case(shown) {
            return Err(StorageError::Confirm(file_type_refused(&U::FILE)));
        }
        Ok(Some(stored))
    }

    /// What `stored`, the object at `key`, starts with, as far as its type is read.
    async fn first_bytes(&self, key: &str, stored: &ObjectMetadata) -> Result<Vec<u8>> {
        use futures_util::TryStreamExt;
        if stored.byte_size == 0 {
            // No range of an empty object is one its store answers.
            return Ok(Vec::new());
        }
        let options = GetOptions {
            if_match: stored.etag.clone(),
            range: Some(GetRange::Bounded(0..SIGNATURE_LEN as u64)),
            ..GetOptions::default()
        };
        let (_, first) = self.transfer(key, options).await?;
        Ok(first.try_collect::<Vec<_>>().await?.concat())
    }

    /// Download an object's full bytes (e.g. a media worker reads the original).
    pub async fn get_bytes(&self, key: &str) -> Result<Bytes> {
        use futures_util::StreamExt;
        let (size, body) = self.transfer(key, GetOptions::default()).await?;
        let mut body = std::pin::pin!(body);
        let Some(first) = body.next().await.transpose()? else {
            return Ok(Bytes::new());
        };
        let Some(second) = body.next().await.transpose()? else {
            return Ok(first);
        };
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or_default());
        bytes.extend_from_slice(&first);
        bytes.extend_from_slice(&second);
        while let Some(chunk) = body.next().await {
            bytes.extend_from_slice(&chunk?);
        }
        Ok(Bytes::from(bytes))
    }

    /// Stream an object's bytes chunk by chunk instead of buffering the whole
    /// body.
    pub async fn get_stream(
        &self,
        key: &str,
    ) -> Result<impl futures_util::Stream<Item = Result<Bytes>> + Send + 'static + use<>> {
        Ok(self.transfer(key, GetOptions::default()).await?.1)
    }

    /// The size of what `options` ask of the object at `key`, and its bytes as
    /// the store sends them.
    async fn transfer(
        &self,
        key: &str,
        options: GetOptions,
    ) -> Result<(
        u64,
        impl futures_util::Stream<Item = Result<Bytes>> + Send + 'static + use<>,
    )> {
        let path = object(key)?;
        let first = self
            .answered(self.store.objects.get_opts(&path, options))
            .await
            .map_err(|error| StorageError::download(&self.store.shown, &error))?;
        let size = first.range.end - first.range.start;
        let body = download(
            Arc::clone(&self.store),
            path,
            first,
            self.config.read_timeout,
            self.config.operation_timeout,
        );
        Ok((size, body))
    }

    /// List the objects stored under `prefix`, one entry at a time, fetching
    /// the next page as the stream is consumed. Pass `""` for every key the
    /// store's URL reaches; a key is read relative to the URL's own prefix.
    ///
    /// `prefix` matches on **path segments**, not on characters: `posts/cover`
    /// is a prefix of `posts/cover/a.png` but not of `posts/cover-2.png`. The
    /// match is recursive, so nested keys are included.
    pub fn list(
        &self,
        prefix: &str,
    ) -> impl futures_util::Stream<Item = Result<ObjectEntry>> + Send + 'static + use<> {
        use futures_util::StreamExt;
        let (budget, backend, store) = (
            self.config.operation_timeout,
            self.store.backend,
            Arc::clone(&self.store),
        );
        let prefix = Path::from(prefix);
        let pages = self
            .store
            .objects
            .list((!prefix.as_ref().is_empty()).then_some(&prefix));
        let entries = Box::pin(futures_util::stream::unfold(
            Some(pages),
            move |pages| async move {
                let mut pages = pages?;
                let entry = match bounded(budget, backend, pages.next()).await {
                    Ok(None) => return None,
                    Ok(Some(entry)) => entry,
                    Err(unanswered) => return Some((Err(unanswered), None)),
                };
                Some((entry, Some(pages)))
            },
        ));
        entries.map(move |meta| match meta {
            Ok(meta) => Ok(ObjectEntry {
                key: meta.location.as_ref().to_string(),
                byte_size: meta.size,
                last_modified: meta.last_modified.into(),
            }),
            Err(e) => Err(StorageError::List {
                store: store.shown.clone(),
                source: SaidFailure::of(&e),
            }),
        })
    }

    /// Upload bytes (e.g. a media worker writes a WebP variant), stored with
    /// what `put` names; refuses a `put` breaking [`Put`]'s rules with
    /// [`StorageError::InvalidArgument`].
    pub async fn put_bytes(
        &self,
        key: &str,
        bytes: impl Into<Bytes> + Send,
        put: &Put,
    ) -> Result<()> {
        let opts = PutOptions {
            attributes: put.attributes()?,
            ..Default::default()
        };
        self.answered(
            self.store
                .objects
                .put_opts(&object(key)?, bytes.into().into(), opts),
        )
        .await
        .map_err(|e| self.put_failed(e))?;
        Ok(())
    }

    /// Upload an object from a byte stream, stored with what `put` names,
    /// without ever holding it whole; refuses a `put` breaking [`Put`]'s rules
    /// with [`StorageError::InvalidArgument`].
    ///
    /// Bytes are buffered into 5 MiB multipart parts, so peak memory is one
    /// part, and the object becomes visible only once every part landed. A
    /// [`StorageError`] converts into `std::io::Error`, so a stream read out of
    /// storage can be written straight back into it.
    ///
    /// Any failure, or dropping this future mid-upload, aborts the upload.
    pub async fn put_stream<S>(&self, key: &str, put: &Put, stream: S) -> Result<()>
    where
        S: futures_util::Stream<Item = std::io::Result<Bytes>> + Send,
    {
        use futures_util::StreamExt;

        let opts = PutMultipartOptions {
            attributes: put.attributes()?,
            ..Default::default()
        };
        let mut upload = UploadGuard::new(
            self.answered(self.store.objects.put_multipart_opts(&object(key)?, opts))
                .await
                .map_err(|e| self.put_failed(e))?,
            Arc::clone(&self.store),
            self.config.operation_timeout,
        );

        let mut stream = std::pin::pin!(stream);
        let mut pending = Part::default();
        while let Some(chunk) = stream.next().await {
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(source) => {
                    upload.abort().await;
                    return Err(StorageError::PutSource(source));
                }
            };
            pending.push(chunk);
            if pending.len < MULTIPART_PART_SIZE {
                continue;
            }
            let part = upload.get().put_part(pending.take());
            if let Err(e) = self.answered(part).await {
                upload.abort().await;
                return Err(self.put_failed(e));
            }
        }

        // The tail ships even when empty: a multipart upload with no part at all
        // is rejected on completion, so a zero-byte stream still needs one.
        let tail = upload.get().put_part(pending.take());
        if let Err(e) = self.answered(tail).await {
            upload.abort().await;
            return Err(self.put_failed(e));
        }
        if let Err(e) = self.answered(upload.get().complete()).await {
            upload.abort().await;
            return Err(self.put_failed(e));
        }
        upload.finished();
        Ok(())
    }

    /// Delete an object. Absent keys succeed, so retention sweeps and
    /// failed-upload cleanup are idempotent.
    pub async fn delete(&self, key: &str) -> Result<()> {
        match self
            .answered(self.store.objects.delete(&object(key)?))
            .await
        {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(StorageError::Delete {
                store: self.store.shown.clone(),
                source: SaidFailure::of(&e),
            }),
        }
    }

    /// An upload's failure, naming the store.
    fn put_failed(&self, error: object_store::Error) -> StorageError {
        StorageError::Put {
            store: self.store.shown.clone(),
            source: SaidFailure::of(&error),
        }
    }

    /// `call`'s answer, or the store's error once the operation budget elapses.
    async fn answered<T>(
        &self,
        call: impl Future<Output = object_store::Result<T>>,
    ) -> object_store::Result<T> {
        bounded(self.config.operation_timeout, self.store.backend, call)
            .await
            .and_then(|answer| answer)
    }
}

/// The bytes of a part not shipped yet, as they came: S3 bounds a part only from
/// below. The chunks under [`GATHERED_BELOW`] are copied into one, since each kept
/// on its own holds far more than its bytes.
#[derive(Default)]
struct Part {
    chunks: Vec<Bytes>,
    gathered: BytesMut,
    len: usize,
}

impl Part {
    fn push(&mut self, chunk: Bytes) {
        self.len += chunk.len();
        if chunk.len() < GATHERED_BELOW {
            self.gathered.extend_from_slice(&chunk);
        } else {
            let gathered = self.gathered.split().freeze();
            self.chunks.extend([gathered, chunk]);
        }
    }

    fn take(&mut self) -> PutPayload {
        self.len = 0;
        self.chunks.push(self.gathered.split().freeze());
        self.chunks.drain(..).collect()
    }
}

/// The object `key` names. An empty key is the bucket's own address, where a read answers
/// the listing of its objects.
fn object(key: &str) -> Result<Path> {
    let path = Path::from(key);
    if path.as_ref().is_empty() {
        return Err(StorageError::InvalidArgument {
            argument: "key",
            reason: "is empty and names no object",
        });
    }
    Ok(path)
}

/// `call`'s output, or once `budget` elapses an error of the `backend` store
/// naming the budget, what sets it, and how the call's last attempt failed
/// when one did before the cut.
pub(crate) async fn bounded<F: Future>(
    budget: Duration,
    backend: &'static str,
    call: F,
) -> object_store::Result<F::Output> {
    match witnessed(tokio::time::timeout(budget, call)).await {
        (Ok(output), _) => Ok(output),
        (Err(_elapsed), last) => Err(object_store::Error::Generic {
            store: backend,
            source: Box::new(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                CallTimedOut {
                    budget,
                    last: last.filter(Exchange::failed),
                },
            )),
        }),
    }
}

/// Holds a multipart upload so that a cancelled one is aborted too: S3 bills
/// orphaned parts until a lifecycle rule sweeps them.
///
/// `Drop` cannot await, so it hands the abort to a detached, best-effort task
/// and says so at `warn`, naming the store.
struct UploadGuard {
    upload: Option<Box<dyn MultipartUpload>>,
    /// The store the upload goes to.
    store: Arc<Store>,
    /// The unit of work that opened the upload, so the detached abort carries
    /// its `trace_id`. Captured at `new`: a dropped future may not drop on the
    /// task that owned it.
    context: TaskContext,
    /// How long the abort waits for the store, as every other call of the
    /// upload does.
    budget: Duration,
}

impl UploadGuard {
    fn new(upload: Box<dyn MultipartUpload>, store: Arc<Store>, budget: Duration) -> Self {
        Self {
            upload: Some(upload),
            store,
            context: TaskContext::current(),
            budget,
        }
    }

    /// The upload itself, for the duration of one call.
    #[expect(
        clippy::expect_used,
        reason = "the upload is taken only by abort or finished, which both consume the guard"
    )]
    fn get(&mut self) -> &mut Box<dyn MultipartUpload> {
        self.upload
            .as_mut()
            .expect("the upload is taken only by `abort` or `finished`, which both consume it")
    }

    /// Abort now and disarm, so an explicit failure path emits its event
    /// before returning.
    async fn abort(&mut self) {
        if let Some(mut upload) = self.upload.take() {
            abort_upload(&mut upload, &self.store, self.budget).await;
        }
    }

    /// The upload completed; there is nothing left to discard.
    fn finished(&mut self) {
        self.upload = None;
    }
}

impl Drop for UploadGuard {
    fn drop(&mut self) {
        let Some(mut upload) = self.upload.take() else {
            return;
        };
        let store = Arc::clone(&self.store);
        let context = self.context.clone();
        let budget = self.budget;
        // A `Drop` cannot prove it runs in a runtime, and panicking while
        // unwinding would replace a billing leak with a crash.
        let runtime = tokio::runtime::Handle::try_current();
        context.span().in_scope(|| {
            tracing::warn!(
                target: crate::TARGET,
                store = %store.shown,
                "multipart upload was cancelled mid-flight; discarding its parts",
            );
            if runtime.is_err() {
                tracing::warn!(
                    target: crate::TARGET,
                    store = %store.shown,
                    "no runtime is available to discard them; they are left for the store's \
                     lifecycle rule",
                );
            }
        });
        if let Ok(handle) = runtime {
            handle.spawn(context.carry(async move {
                abort_upload(&mut upload, &store, budget).await;
            }));
        }
    }
}

/// Discard the parts of a multipart upload that will never complete.
///
/// Both outcomes are logged: `object_store` cannot list multipart uploads, so
/// the event is the only trace of whether the parts were discarded.
async fn abort_upload(upload: &mut Box<dyn MultipartUpload>, store: &Store, budget: Duration) {
    match bounded(budget, store.backend, upload.abort())
        .await
        .and_then(|aborted| aborted)
    {
        Ok(()) => tracing::debug!(
            target: crate::TARGET,
            store = %store.shown,
            "discarded the parts of an interrupted multipart upload",
        ),
        Err(error) => tracing::warn!(
            target: crate::TARGET,
            store = %store.shown,
            error = %nest_rs_core::error_message(&error),
            "multipart upload left dangling parts",
        ),
    }
}

/// `at`, down to the start of its second.
fn whole_second(at: SystemTime) -> SystemTime {
    match at.duration_since(UNIX_EPOCH) {
        Ok(after) => at - Duration::from_nanos(after.subsec_nanos().into()),
        Err(before) => match before.duration().subsec_nanos() {
            0 => at,
            short => at - (Duration::from_secs(1) - Duration::from_nanos(short.into())),
        },
    }
}

/// A signed request: the URL, its method, the headers to send verbatim, and
/// when it lapses.
///
/// The URL is a credential until then: its `Debug` withholds it.
#[derive(Clone)]
#[non_exhaustive]
pub struct PresignedRequest {
    /// The signed URL, query included.
    pub url: String,
    /// The method the URL is signed for, `PUT` or `GET`.
    pub method: Method,
    /// The headers the signature binds, by lowercase name: the request sends
    /// each, verbatim.
    pub headers: Vec<(String, String)>,
    /// When the store stops accepting the URL, to the second, and never later
    /// than it does: never later than the expiry of the credentials that signed
    /// it, when their source names one.
    pub expires_at: SystemTime,
}

impl std::fmt::Debug for PresignedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresignedRequest")
            .field("method", &self.method)
            .field("headers", &self.headers)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Result of a [`Storage::head`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ObjectMetadata {
    /// The object's size in bytes, as the store reports it.
    pub byte_size: u64,
    /// The `Content-Type` the object was stored with, if it was given one.
    pub content_type: Option<String>,
    /// The `Cache-Control` the object was stored with, if it was given one.
    pub cache_control: Option<String>,
    /// The object's ETag, if the store reports one.
    pub etag: Option<String>,
    /// When the object was last written.
    pub last_modified: SystemTime,
    /// The user metadata the object was stored with — S3's `x-amz-meta-*`
    /// headers — keyed by name without the prefix, lowercased as S3 returns it;
    /// each value as the store answers it, an RFC 2047 encoded-word never
    /// decoded.
    pub user_metadata: BTreeMap<String, String>,
}

/// One object yielded by [`Storage::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ObjectEntry {
    /// The object's key, relative to the prefix of the store's URL.
    pub key: String,
    /// The object's size in bytes, as the store reports it.
    pub byte_size: u64,
    /// When the object was last written.
    pub last_modified: SystemTime,
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use futures_util::TryStreamExt;
    use http::StatusCode;
    use nest_rs_config::Surface;
    use nest_rs_core::Secret;
    use nest_rs_testing::__private::StillClock;
    use object_store::ClientOptions;
    use object_store::client::{
        HttpClient, HttpConnector, HttpError, HttpErrorKind, HttpRequest, HttpResponse,
        HttpService, ReqwestConnector,
    };

    use super::*;

    impl Storage {
        /// A client over the store `config` names, opened without its proof,
        /// for the tests of what a call does once it is open.
        fn unproved(config: StorageConfig) -> Self {
            Self::dialing(config, ReqwestConnector::default())
        }

        /// [`unproved`](Self::unproved), its calls to an `s3://` store dialing
        /// through `connector`.
        fn dialing<C: HttpConnector>(config: StorageConfig, connector: C) -> Self {
            Self {
                store: Arc::new(Store::dialing(&config, connector).expect("the store builds")),
                config: Arc::new(config),
            }
        }

        /// [`dialing`](Self::dialing), the AWS default chain reading `read`
        /// for the deployment's variables.
        fn reading<C: HttpConnector>(
            config: StorageConfig,
            connector: C,
            read: &dyn Fn(&str) -> Option<String>,
        ) -> Self {
            Self {
                store: Arc::new(
                    Store::reading(&config, connector, read).expect("the store builds"),
                ),
                config: Arc::new(config),
            }
        }
    }

    /// A client signing with what an EKS Pod Identity endpoint answering
    /// `document` hands out, and that endpoint.
    async fn signing_with_fetched(
        document: String,
        token: &crate::testing::SecretFile,
    ) -> (Storage, nest_rs_testing::HttpsPeer) {
        signing_through(nest_rs_testing::PeerAnswer::body(200, document), token).await
    }

    /// A client signing through an EKS Pod Identity endpoint giving `answer`
    /// every time, and that endpoint.
    async fn signing_through(
        answer: nest_rs_testing::PeerAnswer,
        token: &crate::testing::SecretFile,
    ) -> (Storage, nest_rs_testing::HttpsPeer) {
        let authority = nest_rs_testing::TestAuthority::new();
        let endpoint =
            nest_rs_testing::HttpsPeer::answering(&authority.server(&["127.0.0.1"]), [answer])
                .await;
        let storage = Storage::reading(
            StorageConfig {
                url: "s3://bucket".into(),
                endpoint: Some("https://127.0.0.1:9".into()),
                credentials: crate::StorageCredentials::Chain,
                tls: authority.client_tls(),
                ..StorageConfig::default()
            },
            ReqwestConnector::default(),
            &crate::testing::vars(&[
                (
                    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
                    &endpoint.url("/credentials"),
                ),
                ("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE", token.path()),
            ]),
        );
        (storage, endpoint)
    }

    /// The document an EKS Pod Identity endpoint answers, its credentials
    /// lapsing at `expiration`.
    fn credentials_lapsing(expiration: &str) -> String {
        format!(
            r#"{{"AccessKeyId":"ASIAFETCHED","SecretAccessKey":"fetched-secret","Token":"fetched-token","Expiration":"{expiration}"}}"#
        )
    }

    #[tokio::test]
    async fn a_presigned_url_lapses_no_later_than_the_credentials_that_signed_it() {
        let expiry = jiff::Timestamp::now() + jiff::SignedDuration::from_mins(10);
        let token = crate::testing::SecretFile::new("eks-token", "pod-token");
        let (storage, endpoint) =
            signing_with_fetched(credentials_lapsing(&expiry.to_string()), &token).await;
        let lapses = whole_second(SystemTime::from(expiry));
        let hour = Duration::from_secs(60 * 60);
        let put = storage
            .presign_put("a.png", &Put::new("image/png"), hour)
            .await
            .expect("signed with the fetched credentials");
        let get = storage
            .presign_get("a.png", hour)
            .await
            .expect("signed with the kept credentials");
        for signed in [put, get] {
            assert_eq!(signed.expires_at, lapses, "{:?}", signed.method);
            assert!(
                signed.url.contains("X-Amz-Security-Token"),
                "{}",
                signed.method
            );
        }
        assert_eq!(endpoint.requests().len(), 1, "fetched once");
    }

    #[tokio::test]
    async fn credentials_outliving_the_url_leave_its_own_expiry() {
        let token = crate::testing::SecretFile::new("eks-token", "pod-token");
        let (storage, _endpoint) =
            signing_with_fetched(credentials_lapsing("2099-01-01T00:00:00Z"), &token).await;
        let expires = Duration::from_secs(60 * 60);
        let before = whole_second(SystemTime::now());
        let signed = storage
            .presign_get("a.png", expires)
            .await
            .expect("signed with the fetched credentials");
        let after = whole_second(SystemTime::now());
        assert!(
            before + expires <= signed.expires_at && signed.expires_at <= after + expires,
            "{:?}",
            signed.expires_at
        );
    }

    #[tokio::test]
    async fn a_call_whose_fetch_failed_is_its_own_operations_failure_naming_the_fetch() {
        use futures_util::StreamExt as _;

        let token = crate::testing::SecretFile::new("eks-token", "pod-token");
        let (storage, endpoint) =
            signing_through(nest_rs_testing::PeerAnswer::status(403), &token).await;
        let hour = Duration::from_secs(60 * 60);
        let failed = [
            ("get", storage.get_bytes("a.png").await.expect_err("get")),
            (
                "put",
                storage
                    .put_bytes("a.png", "body", &Put::new("text/plain"))
                    .await
                    .expect_err("put"),
            ),
            (
                "list",
                std::pin::pin!(storage.list(""))
                    .next()
                    .await
                    .expect("an answer")
                    .expect_err("list"),
            ),
            ("head", storage.head("a.png").await.expect_err("head")),
            ("delete", storage.delete("a.png").await.expect_err("delete")),
            (
                "presign",
                storage
                    .presign_get("a.png", hour)
                    .await
                    .expect_err("presign"),
            ),
        ];
        for (operation, error) in &failed {
            let own = match error {
                StorageError::Get { .. } => "get",
                StorageError::Put { .. } => "put",
                StorageError::List { .. } => "list",
                StorageError::Head { .. } => "head",
                StorageError::Delete { .. } => "delete",
                StorageError::Presign { .. } => "presign",
                _ => "another",
            };
            assert_eq!(own, *operation, "{error:?}");
            let said = nest_rs_core::error_message(error);
            assert!(
                said.contains(
                    "signing as container (AWS_CONTAINER_CREDENTIALS_FULL_URI and \
                     AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE): the credential endpoint answered \
                     403 Forbidden"
                ),
                "{operation}: {said}"
            );
        }
        assert_eq!(endpoint.requests().len(), failed.len(), "one fetch a call");
    }

    /// An `s3://` config reaching `endpoint` with a pair of its own.
    fn s3_at(endpoint: &str, allow_http: Surface) -> StorageConfig {
        StorageConfig {
            url: "s3://bucket".into(),
            endpoint: Some(endpoint.into()),
            access_key: "AKIATEST".into(),
            secret_key: "test-secret".into(),
            allow_http,
            ..StorageConfig::default()
        }
    }

    /// What a call `budget` cuts says, before anything its last attempt met.
    fn cut_at(budget: Duration) -> String {
        format!(
            "the call did not end within {budget:?}, every retry included — the budget {} sets",
            nest_rs_config::var_name("storage", "OPERATION_TIMEOUT_SECS")
        )
    }

    /// Where nothing listens: never the port of a dropped listener, which another
    /// test may be given.
    const CLOSED: &str = "127.0.0.1:1";

    /// A multipart upload that talks to nothing but records whether it was
    /// aborted.
    #[derive(Debug)]
    struct NeverUploaded(Arc<AtomicBool>);

    #[async_trait::async_trait]
    impl MultipartUpload for NeverUploaded {
        fn put_part(&mut self, _data: object_store::PutPayload) -> object_store::UploadPart {
            Box::pin(async { Ok(()) })
        }

        async fn complete(&mut self) -> object_store::Result<object_store::PutResult> {
            unreachable!("this double is only ever dropped")
        }

        async fn abort(&mut self) -> object_store::Result<()> {
            self.0.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn small_chunks_of_a_part_are_gathered_and_large_ones_ship_as_they_came() {
        let mut part = Part::default();
        let large = Bytes::from(vec![b'l'; GATHERED_BELOW]);
        for chunk in [&b"ab"[..], b"c"] {
            part.push(Bytes::from_static(chunk));
        }
        part.push(large.clone());
        for _ in 0..10_000 {
            part.push(Bytes::from_static(b"d"));
        }
        assert_eq!(part.len, 3 + large.len() + 10_000);
        let shipped = part.take();
        assert_eq!(shipped.as_ref()[..2], [Bytes::from("abc"), large.clone()]);
        assert_eq!(shipped.as_ref()[2..], [Bytes::from(vec![b'd'; 10_000])]);
        assert_eq!(shipped.as_ref()[1].as_ptr(), large.as_ptr(), "uncopied");
        assert_eq!((part.len, part.take().content_length()), (0, 0));
    }

    #[test]
    fn parts_dropped_outside_a_runtime_are_reported_rather_than_silently_leaked() {
        // A plain thread: a value carried out of a runtime and dropped there.
        let handle = std::thread::spawn(|| {
            let logs = nest_rs_testing::LogCapture::install();
            let aborted = Arc::new(AtomicBool::new(false));
            drop(UploadGuard::new(
                Box::new(NeverUploaded(Arc::clone(&aborted))),
                Arc::new(Store::over(Arc::new(object_store::memory::InMemory::new()))),
                Duration::from_secs(1),
            ));
            assert!(
                !aborted.load(Ordering::SeqCst),
                "with no runtime there is nowhere to issue the abort — that is \
                 the whole reason the line exists",
            );

            let cancelled = logs.expect_one(
                crate::TARGET,
                "multipart upload was cancelled mid-flight; discarding its parts",
            );
            assert_eq!(cancelled.level, "warn");

            let leaked = logs.expect_one(
                crate::TARGET,
                "no runtime is available to discard them; they are left for the store's \
                 lifecycle rule",
            );
            assert_eq!(leaked.level, "warn");
            assert_eq!(
                leaked.field("store").as_deref(),
                Some("memory:///"),
                "the store is where an operator lists what was left: {:?}",
                leaked.fields,
            );
        });
        handle.join().expect("the dropping thread finishes");
    }

    #[tokio::test]
    async fn parts_dropped_inside_a_runtime_are_discarded_rather_than_reported() {
        let logs = nest_rs_testing::LogCapture::install();
        let aborted = Arc::new(AtomicBool::new(false));
        drop(UploadGuard::new(
            Box::new(NeverUploaded(Arc::clone(&aborted))),
            Arc::new(Store::over(Arc::new(object_store::memory::InMemory::new()))),
            Duration::from_secs(1),
        ));
        // The abort is spawned: yield, bounded, until it lands.
        for _ in 0..100 {
            if aborted.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            aborted.load(Ordering::SeqCst),
            "the parts really were discarded — asserting only that the fallback \
             line is absent passes just as well for a branch that does nothing",
        );

        assert!(
            logs.find(
                crate::TARGET,
                "no runtime is available to discard them; they are left for the store's \
                 lifecycle rule",
            )
            .is_empty(),
            "…and it said nothing about leaving them behind: {:#?}",
            logs.events(),
        );
    }

    #[tokio::test]
    async fn a_plaintext_endpoint_is_refused_when_http_is_disallowed_naming_the_opt_in() {
        let Err(refused) = Storage::connect(&s3_at("http://minio:9000", Surface::Closed)).await
        else {
            panic!("a plaintext presigned URL must never be minted");
        };
        assert!(
            matches!(refused, StorageError::PlaintextEndpoint { .. }),
            "got {refused:?}",
        );
        let shown = refused.to_string();
        assert!(
            shown.contains(&nest_rs_config::var_name("storage", "ALLOW_HTTP"))
                && shown.contains("http://minio:9000/"),
            "{shown}"
        );
    }

    #[tokio::test]
    async fn presigning_over_an_encrypted_endpoint_is_untouched() {
        // Signing is local: no server is needed.
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let signed = storage
            .presign_get("k", Duration::from_secs(900))
            .await
            .expect("https is always allowed");
        assert!(
            signed.url.starts_with("https://s3.example/bucket/k?"),
            "{}",
            signed.url
        );
        assert_eq!(signed.method, Method::GET);
        assert!(signed.headers.is_empty(), "{:?}", signed.headers);
    }

    #[tokio::test]
    async fn no_call_reaches_the_bucket_itself_by_an_empty_key() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let (put, quarter) = (Put::new("image/png"), Duration::from_secs(900));
        for key in ["", "/", "//"] {
            let nothing = futures_util::stream::empty();
            for refused in [
                storage.presign_put(key, &put, quarter).await.map(drop),
                storage.presign_get(key, quarter).await.map(drop),
                storage.head(key).await.map(drop),
                storage.get_bytes(key).await.map(drop),
                storage.get_stream(key).await.map(drop),
                storage.put_bytes(key, "", &put).await,
                storage.put_stream(key, &put, nothing).await,
                storage.delete(key).await,
            ] {
                let refused = refused.expect_err("the bucket is no object");
                assert_eq!(
                    refused.to_string(),
                    "refusing the call: `key` is empty and names no object",
                    "{key:?}"
                );
            }
        }
    }

    #[tokio::test]
    async fn a_presigned_key_is_addressed_under_the_urls_prefix() {
        let storage = Storage::unproved(StorageConfig {
            url: "s3://bucket/tenants/acme".into(),
            ..s3_at("https://s3.example", Surface::Closed)
        });
        let signed = storage
            .presign_put(
                "covers/a.png",
                &Put::new("image/png"),
                Duration::from_secs(900),
            )
            .await
            .expect("signing is local");
        assert!(
            signed
                .url
                .starts_with("https://s3.example/bucket/tenants/acme/covers/a.png?"),
            "{}",
            signed.url
        );
    }

    /// The query parameters of a signed URL, decoded.
    fn signed_query(url: &str) -> Vec<(String, String)> {
        url::Url::parse(url)
            .expect("a signed URL parses")
            .query_pairs()
            .into_owned()
            .collect()
    }

    /// When the store stops accepting a signed URL, read off the URL itself:
    /// its `X-Amz-Date`, in the format object_store writes it, plus its
    /// `X-Amz-Expires`.
    fn lapse_of(url: &str) -> SystemTime {
        let query = signed_query(url);
        let param = |name: &str| {
            query
                .iter()
                .find_map(|(key, value)| (key == name).then_some(value.as_str()))
                .expect("a signed URL carries its date and its lifetime")
        };
        let signed_at =
            chrono::NaiveDateTime::parse_from_str(param("X-Amz-Date"), "%Y%m%dT%H%M%SZ")
                .expect("X-Amz-Date is SigV4's basic format")
                .and_utc();
        let lifetime = param("X-Amz-Expires")
            .parse()
            .expect("X-Amz-Expires is whole seconds");
        SystemTime::from(signed_at) + Duration::from_secs(lifetime)
    }

    #[test]
    fn an_instant_is_taken_down_to_its_second_on_either_side_of_the_epoch() {
        let ms = Duration::from_millis;
        for (at, second) in [
            (UNIX_EPOCH, UNIX_EPOCH),
            (UNIX_EPOCH + ms(1_300), UNIX_EPOCH + ms(1_000)),
            (UNIX_EPOCH + ms(2_000), UNIX_EPOCH + ms(2_000)),
            (UNIX_EPOCH - ms(1_300), UNIX_EPOCH - ms(2_000)),
            (UNIX_EPOCH - ms(2_000), UNIX_EPOCH - ms(2_000)),
        ] {
            assert_eq!(whole_second(at), second, "{at:?}");
        }
    }

    #[tokio::test]
    async fn a_presigned_url_never_lapses_before_its_expires_at_for_either_method() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let expires = Duration::from_secs(900);
        let put = storage
            .presign_put("k", &Put::new("image/png"), expires)
            .await
            .expect("signing is local");
        let get = storage
            .presign_get("k", expires)
            .await
            .expect("signing is local");
        for signed in [put, get] {
            let lapse = lapse_of(&signed.url);
            assert!(
                lapse
                    .duration_since(signed.expires_at)
                    .is_ok_and(|ahead| ahead <= Duration::from_secs(1)),
                "{}: expires_at {:?} is at or before the URL's own lapse {lapse:?}, \
                 within a second of it",
                signed.method,
                signed.expires_at,
            );
        }
    }

    #[tokio::test]
    async fn a_presigned_put_binds_its_content_type_for_the_uploader_to_send() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let put = storage
            .presign_put(
                "covers/a.png",
                &Put::new("image/png"),
                Duration::from_secs(900),
            )
            .await
            .expect("signing is local");

        assert_eq!(put.method, Method::PUT);
        assert_eq!(
            put.headers,
            [("content-type".to_owned(), "image/png".to_owned())],
            "the uploader sends the signed type verbatim"
        );
        assert!(
            signed_query(&put.url)
                .contains(&("X-Amz-SignedHeaders".into(), "content-type;host".into())),
            "the type is folded into the signature: {:?}",
            signed_query(&put.url)
        );
    }

    #[tokio::test]
    async fn a_presigned_put_binds_its_user_metadata_for_the_uploader_to_send() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let put = storage
            .presign_put(
                "covers/a.png",
                &Put::new("image/png").with_user_metadata([("Environment", "staging")]),
                Duration::from_secs(900),
            )
            .await
            .expect("signing is local");

        assert_eq!(
            put.headers,
            [
                ("content-type".to_owned(), "image/png".to_owned()),
                ("x-amz-meta-environment".to_owned(), "staging".to_owned()),
            ],
            "the uploader sends each signed header verbatim"
        );
        assert!(
            signed_query(&put.url).contains(&(
                "X-Amz-SignedHeaders".into(),
                "content-type;host;x-amz-meta-environment".into()
            )),
            "the metadata is folded into the signature: {:?}",
            signed_query(&put.url)
        );
    }

    #[tokio::test]
    async fn a_presigned_put_binds_its_cache_policy_spaces_and_commas_included() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let policy = "public, max-age=31536000, immutable";
        let put = storage
            .presign_put(
                "covers/a.png",
                &Put::new("image/png").with_cache_control(policy),
                Duration::from_secs(900),
            )
            .await
            .expect("signing is local");

        assert_eq!(
            put.headers,
            [
                ("content-type".to_owned(), "image/png".to_owned()),
                ("cache-control".to_owned(), policy.to_owned()),
            ],
            "the uploader sends each signed header verbatim"
        );
        assert!(
            signed_query(&put.url).contains(&(
                "X-Amz-SignedHeaders".into(),
                "cache-control;content-type;host".into()
            )),
            "the policy is folded into the signature: {:?}",
            signed_query(&put.url)
        );
    }

    #[tokio::test]
    async fn a_content_type_no_header_carries_is_refused_naming_the_field_never_the_value() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        for content_type in [
            "",
            " ",
            "text/html\r\nx-injected: yes",
            " audio/mpeg",
            "audio/mpeg\t",
            "audio/mpég",
            "audio/\u{7f}mpeg",
        ] {
            let refused = storage
                .presign_put("k", &Put::new(content_type), Duration::from_secs(60))
                .await
                .expect_err("no header can carry it");
            assert!(
                matches!(
                    refused,
                    StorageError::InvalidArgument {
                        argument: "Put::content_type",
                        ..
                    }
                ),
                "{content_type:?}: {refused:?}"
            );
            let said = nest_rs_core::error_message(&refused);
            assert!(said.contains("Put::content_type"), "{said}");
            for part in ["x-injected", "mpeg", "mpég"] {
                assert!(
                    !content_type.contains(part) || !said.contains(part),
                    "{content_type:?}: the value is described, never quoted: {said}"
                );
            }
        }
    }

    #[tokio::test]
    async fn an_expiry_sigv4_cannot_sign_is_refused_for_either_method_on_either_backend() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let memory = memory().await;
        let week = Duration::from_secs(7 * 24 * 60 * 60);
        for expires in [
            Duration::ZERO,
            Duration::from_millis(999),
            week + Duration::from_millis(500),
            week + Duration::from_secs(1),
            Duration::MAX,
        ] {
            for signing in [&storage, &memory] {
                let put = signing
                    .presign_put("k", &Put::new("image/png"), expires)
                    .await
                    .expect_err("SigV4 signs 1 second to 7 days");
                let get = signing
                    .presign_get("k", expires)
                    .await
                    .expect_err("SigV4 signs 1 second to 7 days");
                for refused in [put, get] {
                    assert!(
                        matches!(
                            refused,
                            StorageError::InvalidArgument {
                                argument: "expires",
                                ..
                            }
                        ),
                        "{} {expires:?}: {refused:?}",
                        signing.url()
                    );
                }
            }
        }
        for expires in [Duration::from_secs(1), week] {
            storage
                .presign_get("k", expires)
                .await
                .expect("SigV4's bounds are signed");
        }
    }

    #[tokio::test]
    async fn a_put_presign_put_refuses_is_refused_before_an_expiry_sigv4_cannot_sign_on_either_backend()
     {
        let s3 = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let memory = memory().await;
        for (put, argument) in [
            (Put::new(""), "Put::content_type"),
            (
                Put::new("text/csv").with_user_metadata([("work space", "v")]),
                "Put::user_metadata",
            ),
            (
                Put::new("text/plain; charset=utf-8").with_user_metadata([("tags", "a,b")]),
                "Put::content_type",
            ),
            (
                Put::new("text/csv").with_user_metadata([("tags", "a,b")]),
                "Put::user_metadata",
            ),
        ] {
            for expires in [Duration::ZERO, Duration::MAX] {
                for signing in [&s3, &memory] {
                    let refused = signing
                        .presign_put("k", &put, expires)
                        .await
                        .expect_err("the `Put` is refused");
                    assert!(
                        matches!(
                            refused,
                            StorageError::InvalidArgument { argument: a, .. } if a == argument
                        ),
                        "{} {expires:?}: {refused:?}",
                        signing.url()
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn a_presigned_requests_debug_withholds_the_signed_url() {
        let storage = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let get = storage
            .presign_get("users/ada/avatar.png", Duration::from_secs(60))
            .await
            .expect("signing is local");
        let shown = format!("{get:?}");
        assert!(
            shown.contains("GET") && !shown.contains("X-Amz-Signature") && !shown.contains("ada"),
            "a signed URL is a credential until it lapses: {shown}"
        );
    }

    /// A config built in code skips `from_env`: the client refuses what the
    /// read would have, before anything is signed or sent.
    #[tokio::test]
    async fn a_client_built_in_code_refuses_what_the_boot_refuses_naming_the_variables() {
        let issued = nest_rs_testing::TestAuthority::new().client("nestrs-test-client");
        let inline = |pem: &str| nest_rs_config::Material::inline(pem);
        for (config, names) in [
            (
                StorageConfig {
                    tls: nest_rs_config::ClientTls::new(
                        None,
                        Some(nest_rs_config::TlsIdentity::new(
                            inline(&issued.cert),
                            inline(&issued.key),
                        )),
                    ),
                    ..s3_at("https://s3.example", Surface::Closed)
                },
                "TLS_CERT",
            ),
            (
                StorageConfig {
                    tls: nest_rs_config::ClientTls::new(Some(inline("no certificate")), None),
                    ..s3_at("https://s3.example", Surface::Closed)
                },
                "TLS_CA_CERT",
            ),
            (
                StorageConfig {
                    operation_timeout: Duration::ZERO,
                    ..s3_at("https://s3.example", Surface::Closed)
                },
                "OPERATION_TIMEOUT_SECS",
            ),
            (
                StorageConfig {
                    secret_key: Secret::default(),
                    ..s3_at("https://s3.example", Surface::Closed)
                },
                "SECRET_KEY",
            ),
            (
                StorageConfig {
                    url: "gs://bucket".into(),
                    ..s3_at("https://s3.example", Surface::Closed)
                },
                "URL",
            ),
        ] {
            let Err(refused) = Storage::connect(&config).await else {
                panic!("{names}: a config the boot refuses opens nothing");
            };
            let shown = nest_rs_core::error_message(&refused);
            assert!(
                matches!(refused, StorageError::Init(_))
                    && (shown.contains(&nest_rs_config::var_name("storage", names))
                        || shown.contains("StorageConfig::operation_timeout")),
                "{names}: {shown}"
            );
        }
    }

    /// A client of the in-process store, as a test profile opens it.
    async fn memory() -> Storage {
        nest_rs_testing::load_project_env();
        Storage::connect(&StorageConfig {
            url: "memory:///".into(),
            ..StorageConfig::default()
        })
        .await
        .expect("memory opens in a test profile")
    }

    #[tokio::test]
    async fn a_value_holding_a_space_or_a_comma_is_refused_by_presign_put_on_either_backend_and_stored_by_an_upload()
     {
        let s3 = Storage::unproved(s3_at("https://s3.example", Surface::Closed));
        let memory = memory().await;

        for (put, argument) in [
            (Put::new("text/plain; charset=utf-8"), "Put::content_type"),
            (
                Put::new("text/csv").with_user_metadata([("workspace-id", "zzqx 1")]),
                "Put::user_metadata",
            ),
            (
                Put::new("multipart/mixed;boundary=zzqx,1"),
                "Put::content_type",
            ),
            (
                Put::new("text/csv").with_user_metadata([("tags", "zzqx,draft")]),
                "Put::user_metadata",
            ),
        ] {
            for storage in [&s3, &memory] {
                let refused = storage
                    .presign_put("k", &put, Duration::from_secs(60))
                    .await
                    .expect_err("a presigned `PUT` cannot bind a space or a comma");
                assert!(
                    matches!(
                        refused,
                        StorageError::InvalidArgument { argument: a, .. } if a == argument
                    ),
                    "{put:?}: {refused:?}"
                );
                let printed = nest_rs_testing::printed(&refused);
                for part in ["zzqx", "charset", "boundary", "draft"] {
                    assert!(!printed.contains(part), "{put:?}: {printed}");
                }
            }
        }

        let put = Put::new("text/plain; charset=utf-8")
            .with_user_metadata([("workspace-id", "zzqx 1"), ("tags", "public,draft")]);
        memory
            .put_bytes("bytes", "body", &put)
            .await
            .expect("an upload sends its own value");
        memory
            .put_stream(
                "stream",
                &put,
                futures_util::stream::iter([Ok(Bytes::from_static(b"body"))]),
            )
            .await
            .expect("an upload sends its own value");
        for key in ["bytes", "stream"] {
            let stored = memory
                .head(key)
                .await
                .expect("memory answers")
                .expect("the object is stored");
            assert_eq!(
                stored.content_type.as_deref(),
                Some("text/plain; charset=utf-8"),
                "{key}"
            );
            assert_eq!(stored.user_metadata["workspace-id"], "zzqx 1", "{key}");
            assert_eq!(stored.user_metadata["tags"], "public,draft", "{key}");
        }

        let signed = s3
            .presign_put(
                "k",
                &Put::new("text/plain;charset=utf-8").with_user_metadata([("workspace-id", "ws1")]),
                Duration::from_secs(60),
            )
            .await
            .expect("a spaceless `Put` is signed");
        assert_eq!(
            signed.headers,
            [
                (
                    "content-type".to_owned(),
                    "text/plain;charset=utf-8".to_owned()
                ),
                ("x-amz-meta-workspace-id".to_owned(), "ws1".to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn memory_signs_nothing_and_says_which_backend_cannot() {
        let storage = memory().await;
        let refused = storage
            .presign_put("k", &Put::new("image/png"), Duration::from_secs(60))
            .await
            .expect_err("no signer");
        assert!(
            matches!(
                refused,
                StorageError::Unsupported {
                    operation: "presign",
                    backend: "memory"
                }
            ),
            "{refused:?}"
        );
    }

    /// An S3 that accepts every connection and never answers. The clock stops
    /// at the first accept, so the budget is waited out for free.
    async fn silent_store() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind a local listener");
        let addr = listener.local_addr().expect("a bound address");
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                let (socket, _) = listener.accept().await.expect("accept");
                if held.is_empty() {
                    tokio::time::pause();
                }
                held.push(socket);
            }
        });
        format!("http://{addr}")
    }

    /// Whether `socket` gave a whole request's head before its client hung up.
    async fn read_request(socket: &mut (impl tokio::io::AsyncRead + Unpin)) -> bool {
        use tokio::io::AsyncReadExt;

        let mut request = Vec::new();
        let mut buf = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            match socket.read(&mut buf).await {
                Ok(read) if read > 0 => request.extend_from_slice(&buf[..read]),
                _ => return false,
            }
        }
        true
    }

    /// A store that answers its first request with a `503`, then stops the
    /// clock and answers nothing more, so the budget cuts the retry.
    async fn store_answering_once() -> String {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind a local listener");
        let addr = listener.local_addr().expect("a bound address");
        tokio::spawn(async move {
            let mut held = Vec::new();
            let (mut socket, _) = listener.accept().await.expect("accept");
            assert!(
                read_request(&mut socket).await,
                "the client hung up before its request ended"
            );
            socket
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n")
                .await
                .expect("answer the first request");
            tokio::time::pause();
            held.push(socket);
            loop {
                let (socket, _) = listener.accept().await.expect("accept");
                held.push(socket);
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn a_store_that_answered_before_the_cut_is_not_said_to_have_been_silent() {
        let budget = StorageConfig::default().operation_timeout;
        let storage = Storage::unproved(s3_at(&store_answering_once().await, Surface::Open));
        let refused = tokio::time::timeout(budget * 2, storage.head("k"))
            .await
            .expect("cut within the budget")
            .expect_err("a store answering only a 503 returns nothing");
        let chain = nest_rs_core::error_message(&refused);
        assert!(
            chain.contains(&cut_at(budget)) && !chain.contains("did not answer"),
            "{chain}"
        );
    }

    #[tokio::test]
    async fn a_refusal_stalling_its_document_is_named_by_the_budgets_cut() {
        let clock = StillClock::hold();
        let budget = StorageConfig::default().operation_timeout;
        let authority = nest_rs_testing::TestAuthority::new();
        let peer = nest_rs_testing::HttpsPeer::answering(
            &authority.server(&["127.0.0.1"]),
            [nest_rs_testing::PeerAnswer::stalling(403)],
        )
        .await;
        let storage = Storage::unproved(StorageConfig {
            tls: authority.client_tls(),
            ..s3_at(&peer.url(""), Surface::Closed)
        });
        let read = tokio::time::timeout(budget * 2, storage.get_bytes("k"));
        let refused = clock
            .elapse_once(|| peer.requests().len() == 1, read)
            .await
            .expect("cut within the budget")
            .expect_err("nothing comes back");
        let chain = nest_rs_core::error_message(&refused);
        assert!(
            chain.ends_with(&format!(
                "{}: the store answered 403 Forbidden",
                cut_at(budget)
            )),
            "{chain}"
        );
    }

    /// No clock is read: a loaded machine moves where the call ends — its
    /// retries' own error, or the budget's cut past a stalled last attempt —
    /// and never what it names.
    #[tokio::test]
    async fn a_refused_connection_names_its_cause_however_the_call_ends() {
        let storage = Storage::unproved(StorageConfig {
            operation_timeout: Duration::from_secs(1),
            ..s3_at(&format!("http://{CLOSED}"), Surface::Open)
        });
        let refused = storage.head("k").await.expect_err("nothing listens");
        let chain = nest_rs_core::error_message(&refused);
        assert!(
            chain.contains("could not connect: Connection refused"),
            "{chain}"
        );
    }

    /// A key as an app's may be, holding its user's input, and what marks it in
    /// anything that prints.
    const MARKED_KEY: &str = "users/zzqx-ada/avatar.png";
    const MARK: &str = "zzqx";

    /// The failure of every call addressing [`MARKED_KEY`] on `storage`, none
    /// succeeding.
    async fn every_call_failing(storage: &Storage) -> Vec<StorageError> {
        use futures_util::StreamExt as _;

        let source = futures_util::stream::once(async { Ok(Bytes::from_static(b"body")) });
        vec![
            storage.head(MARKED_KEY).await.expect_err("head"),
            storage.get_bytes(MARKED_KEY).await.expect_err("get_bytes"),
            storage
                .put_bytes(MARKED_KEY, "body", &Put::new("text/plain"))
                .await
                .expect_err("put_bytes"),
            storage
                .put_stream(MARKED_KEY, &Put::new("text/plain"), source)
                .await
                .expect_err("put_stream"),
            storage.delete(MARKED_KEY).await.expect_err("delete"),
            std::pin::pin!(storage.list(MARKED_KEY))
                .next()
                .await
                .expect("an answer")
                .expect_err("list"),
        ]
    }

    /// What reqwest and object_store quote of a request they could not send: its
    /// URI, the key among it.
    #[tokio::test]
    async fn no_call_a_store_never_answered_prints_the_key_or_the_uri() {
        let logs = nest_rs_testing::LogCapture::install();
        let storage = Storage::unproved(StorageConfig {
            operation_timeout: Duration::from_millis(200),
            ..s3_at(&format!("http://{CLOSED}"), Surface::Open)
        });
        for failed in every_call_failing(&storage).await {
            let printed = nest_rs_testing::printed(&failed);
            assert!(printed.contains("could not connect"), "{printed}");
            assert!(!printed.contains(MARK), "{printed}");
        }
        assert!(!logs.quotes(MARK), "{:#?}", logs.events());
    }

    /// A store answering every request with `status` and a document naming the
    /// key it was asked for, as S3's do, over plain HTTP.
    async fn store_answering_with_the_key(status: &'static str) -> String {
        use tokio::io::AsyncWriteExt;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind a local listener");
        let addr = listener.local_addr().expect("a bound address");
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    if !read_request(&mut socket).await {
                        return;
                    }
                    let document = format!("<Error><Key>{MARKED_KEY}</Key></Error>");
                    let answer = format!(
                        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n\
                         {document}",
                        document.len()
                    );
                    socket.write_all(answer.as_bytes()).await.ok();
                });
            }
        });
        format!("http://{addr}")
    }

    /// What object_store quotes of an answer it took for a failure: the request's
    /// URI, the object's path, and the document.
    #[tokio::test]
    async fn no_call_a_store_refused_prints_the_key_the_uri_or_the_document() {
        let logs = nest_rs_testing::LogCapture::install();
        for status in ["400 Bad Request", "500 Internal Server Error"] {
            let endpoint = store_answering_with_the_key(status).await;
            let storage = Storage::unproved(StorageConfig {
                operation_timeout: Duration::from_millis(200),
                ..s3_at(&endpoint, Surface::Open)
            });
            for failed in every_call_failing(&storage).await {
                let printed = nest_rs_testing::printed(&failed);
                for quoted in [MARK, "<Error>"] {
                    assert!(!printed.contains(quoted), "{status}, {quoted}: {printed}");
                }
            }
        }
        assert!(!logs.quotes(MARK), "{:#?}", logs.events());
    }

    /// A boot refusing what a deployment wrote quotes none of it: a credential in
    /// the URL or the endpoint, what a URL holds beyond its bucket, material no
    /// client could read.
    #[tokio::test]
    async fn no_refused_config_prints_what_it_holds() {
        use nest_rs_config::{ClientTls, Material, TlsIdentity};

        let open_at = || s3_at(&format!("https://{CLOSED}"), Surface::Closed);
        let garbled = format!("-----BEGIN PRIVATE KEY-----\n{MARK}\n-----END PRIVATE KEY-----\n");
        let configs = [
            StorageConfig {
                url: format!("s3://app:{MARK}@bucket"),
                ..open_at()
            },
            StorageConfig {
                url: format!("s3://bucket?secret={MARK}"),
                ..open_at()
            },
            StorageConfig {
                url: format!("s3://[{MARK}"),
                ..open_at()
            },
            StorageConfig {
                endpoint: Some(format!("https://app:{MARK}@{CLOSED}")),
                operation_timeout: Duration::from_millis(200),
                ..open_at()
            },
            StorageConfig {
                endpoint: Some(format!("http://app:{MARK}@{CLOSED}")),
                ..open_at()
            },
            StorageConfig {
                secret_key: MARK.into(),
                operation_timeout: Duration::from_millis(200),
                ..open_at()
            },
            StorageConfig {
                tls: ClientTls::new(Some(Material::inline(garbled.clone())), None),
                ..open_at()
            },
            StorageConfig {
                tls: ClientTls::new(
                    None,
                    Some(TlsIdentity::new(
                        Material::inline(garbled.clone()),
                        Material::inline(garbled.clone()),
                    )),
                ),
                ..open_at()
            },
        ];
        for config in configs {
            let Err(refused) = Storage::connect(&config).await else {
                panic!("{config:?}: nothing to open");
            };
            let printed = nest_rs_testing::printed(&refused);
            assert!(!printed.contains(MARK), "{printed}");
        }
    }

    /// A download of nothing is the failure a caller decides on, and it says so
    /// without the path object_store's sentence quotes, whichever backend answers.
    #[tokio::test]
    async fn a_download_of_no_object_prints_nothing_of_its_key() {
        let memory = memory().await;
        let s3 = Storage::unproved(s3_at(
            &store_answering_with_the_key("404 Not Found").await,
            Surface::Open,
        ));
        for storage in [memory, s3] {
            let missing = storage
                .get_bytes(MARKED_KEY)
                .await
                .expect_err("no object there");
            let printed = nest_rs_testing::printed(&missing);
            assert!(!printed.contains(MARK), "{printed}");
            assert!(!printed.contains("<Error>"), "{printed}");
        }
    }

    /// How one exchange with an S3 double ends.
    type Exchanged = std::result::Result<HttpResponse, HttpError>;

    /// An S3 double whose first request meets `first` and every later one
    /// waits forever, so the budget cuts the retry that follows.
    #[derive(Debug, Clone)]
    struct FailingOnce {
        first: fn() -> Exchanged,
        met: Arc<AtomicBool>,
    }

    impl HttpConnector for FailingOnce {
        fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
            Ok(HttpClient::new(self.clone()))
        }
    }

    #[async_trait::async_trait]
    impl HttpService for FailingOnce {
        async fn call(&self, _request: HttpRequest) -> Exchanged {
            if self.met.swap(true, Ordering::SeqCst) {
                std::future::pending().await
            } else {
                (self.first)()
            }
        }
    }

    /// What S3 answers a `HEAD` or a `GET` of an object of no bytes.
    fn empty_object() -> HttpResponse {
        let mut answer = HttpResponse::new(String::new().into());
        let headers = answer.headers_mut();
        headers.insert("content-length", http::HeaderValue::from_static("0"));
        headers.insert("etag", http::HeaderValue::from_static("\"etag\""));
        headers.insert(
            "last-modified",
            http::HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"),
        );
        answer
    }

    /// An S3 double answering `503` to its first request and `200` to every
    /// later one, so object_store's retry of the first lands.
    #[derive(Debug, Clone, Default)]
    struct UnavailableOnce {
        met: Arc<AtomicBool>,
    }

    impl HttpConnector for UnavailableOnce {
        fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
            Ok(HttpClient::new(self.clone()))
        }
    }

    #[async_trait::async_trait]
    impl HttpService for UnavailableOnce {
        async fn call(&self, _request: HttpRequest) -> Exchanged {
            if !self.met.swap(true, Ordering::SeqCst) {
                let mut answer = HttpResponse::new(String::new().into());
                *answer.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
                return Ok(answer);
            }
            Ok(empty_object())
        }
    }

    /// An S3 double holding a PNG replaced, or deleted where it says so, before
    /// its first `GET`.
    #[derive(Debug, Clone)]
    struct Overwritten {
        deleted: bool,
        met: Arc<AtomicBool>,
    }

    impl HttpConnector for Overwritten {
        fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
            Ok(HttpClient::new(self.clone()))
        }
    }

    #[async_trait::async_trait]
    impl HttpService for Overwritten {
        async fn call(&self, request: HttpRequest) -> Exchanged {
            let read = request.method() == http::Method::GET;
            let mut answer = empty_object();
            if read && !self.met.swap(true, Ordering::SeqCst) {
                *answer.status_mut() = StatusCode::PRECONDITION_FAILED;
            } else if self.deleted && self.met.load(Ordering::SeqCst) {
                *answer.status_mut() = StatusCode::NOT_FOUND;
            } else if read {
                *answer.status_mut() = StatusCode::PARTIAL_CONTENT;
                *answer.body_mut() = b"\x89PNG\r\n\x1A\n".to_vec().into();
            }
            for (name, value) in [
                ("content-length", "8"),
                ("content-range", "bytes 0-7/8"),
                ("content-type", "image/png"),
            ] {
                answer
                    .headers_mut()
                    .insert(name, http::HeaderValue::from_static(value));
            }
            Ok(answer)
        }
    }

    /// Whoever holds the presigned URL writes the object again at any time, so
    /// that is no failure of the store's.
    #[tokio::test]
    async fn confirm_reads_an_object_overwritten_under_it_again() {
        struct Cover;
        impl Upload for Cover {
            const FILE: nest_rs_core::FileDeclaration =
                nest_rs_core::FileDeclaration::new("file", 16, &["image/png"]);
        }
        for deleted in [false, true] {
            let storage = Storage::dialing(
                s3_at("https://s3.test", Surface::Closed),
                Overwritten {
                    deleted,
                    met: Arc::default(),
                },
            );
            let confirmed = storage.confirm::<Cover>("k").await.expect("confirm");
            assert_eq!(confirmed.is_none(), deleted);
        }
    }

    /// The `http.request.resend_count` of each request recorded, in order.
    static RESENDS: std::sync::Mutex<Vec<Option<String>>> = std::sync::Mutex::new(Vec::new());

    fn capture_resends(operation: &nest_rs_core::client_operation::ClientOperation<'_>) {
        RESENDS.lock().expect("the resends").push(
            operation
                .attribute(nest_rs_core::client_operation::HTTP_REQUEST_RESEND_COUNT)
                .map(|count| count.to_string()),
        );
    }

    /// A request object_store sends again after it failed says it is a
    /// resending; the first sending says nothing.
    #[tokio::test(start_paused = true)]
    async fn a_request_the_store_retries_is_recorded_as_sent_again() {
        nest_rs_core::__private::set_client_recorder(capture_resends, true);
        let storage = Storage::dialing(
            s3_at("http://store.test", Surface::Open),
            UnavailableOnce::default(),
        );

        storage.head("k").await.expect("the retry is answered");

        assert_eq!(
            *RESENDS.lock().expect("the resends"),
            [None, Some("1".to_owned())]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_the_budget_cuts_names_what_its_last_attempt_met() {
        let budget = Duration::from_secs(1);
        let refused: fn() -> Exchanged = || {
            Err(HttpError::new(
                HttpErrorKind::Connect,
                std::io::Error::from(std::io::ErrorKind::ConnectionRefused),
            ))
        };
        let unavailable: fn() -> Exchanged = || {
            let mut answer = HttpResponse::new(String::new().into());
            *answer.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
            Ok(answer)
        };
        for (first, met) in [
            (refused, "could not connect: connection refused"),
            (unavailable, "the store answered 503 Service Unavailable"),
        ] {
            let storage = Storage::dialing(
                StorageConfig {
                    operation_timeout: budget,
                    ..s3_at("https://s3.test", Surface::Closed)
                },
                FailingOnce {
                    first,
                    met: Arc::default(),
                },
            );
            let cut = storage
                .head("k")
                .await
                .expect_err("nothing answers past the first attempt");
            let chain = nest_rs_core::error_message(&cut);
            assert!(
                chain.ends_with(&format!("{}: {met}", cut_at(budget))),
                "{chain}"
            );
        }
    }

    /// An S3 double keeping the `traceparent` each request carried, and
    /// answering `404` to all.
    #[derive(Debug, Clone, Default)]
    struct Heard(Arc<std::sync::Mutex<Vec<Option<String>>>>);

    impl HttpConnector for Heard {
        fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
            Ok(HttpClient::new(self.clone()))
        }
    }

    #[async_trait::async_trait]
    impl HttpService for Heard {
        async fn call(&self, request: HttpRequest) -> Exchanged {
            let traceparent = request
                .headers()
                .get("traceparent")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            self.0.lock().expect("the heard").push(traceparent);
            let mut answer = HttpResponse::new(String::new().into());
            *answer.status_mut() = StatusCode::NOT_FOUND;
            Ok(answer)
        }
    }

    /// An S3 double answering a listing with [`ONE_OBJECT_PAGE`], a deletion
    /// with [`DELETED_K`], and every other request as an object of no bytes
    /// whose header of this name holds these bytes, sent raw.
    #[derive(Debug, Clone)]
    struct AnsweringRaw(&'static str, &'static [u8]);

    /// `café`, its UTF-8 bytes.
    const CAFE: &[u8] = "caf\u{e9}".as_bytes();

    /// A type padded with a no-break space, as a verifier folding Unicode
    /// whitespace admits it for one signed bare.
    const PADDED: &[u8] = "\u{a0}text/csv".as_bytes();

    /// A bucket's listing holding `k` alone, as S3 answers it.
    const ONE_OBJECT_PAGE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
        <ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
        <Name>bucket</Name><Prefix></Prefix><KeyCount>1</KeyCount><MaxKeys>1000</MaxKeys>\
        <IsTruncated>false</IsTruncated><Contents><Key>k</Key>\
        <LastModified>2015-10-21T07:28:00.000Z</LastModified><ETag>\"etag\"</ETag>\
        <Size>0</Size></Contents></ListBucketResult>";

    /// S3's answer to a `POST ?delete` of `k`, the request object_store
    /// deletes with.
    const DELETED_K: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
        <DeleteResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
        <Deleted><Key>k</Key></Deleted></DeleteResult>";

    impl HttpConnector for AnsweringRaw {
        fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
            Ok(HttpClient::new(self.clone()))
        }
    }

    #[async_trait::async_trait]
    impl HttpService for AnsweringRaw {
        async fn call(&self, request: HttpRequest) -> Exchanged {
            match request.uri().query() {
                Some("delete") => return Ok(HttpResponse::new(DELETED_K.to_owned().into())),
                Some(query) if query.contains("list-type=2") => {
                    return Ok(HttpResponse::new(ONE_OBJECT_PAGE.to_owned().into()));
                }
                _ => {}
            }
            let mut answer = empty_object();
            answer.headers_mut().insert(
                self.0,
                http::HeaderValue::from_bytes(self.1).expect("a field value"),
            );
            Ok(answer)
        }
    }

    /// object_store reads each of these headers as visible ASCII or fails the
    /// call: the canary of `.claude/upstream/object_store.md`. `head` returns
    /// them; a download returns none, and reads the object.
    #[tokio::test]
    async fn an_object_answered_with_a_header_outside_visible_ascii_is_downloaded_and_head_fails_saying_what_it_holds()
     {
        for (name, what) in [
            ("x-amz-meta-zzqx", "user metadata"),
            ("content-type", "Content-Type"),
            ("cache-control", "Cache-Control"),
        ] {
            for raw in [CAFE, PADDED] {
                let storage = Storage::dialing(
                    s3_at("https://s3.test", Surface::Closed),
                    AnsweringRaw(name, raw),
                );
                let head = storage.head("k").await;
                let Err(head @ StorageError::Head { .. }) = head else {
                    panic!("{name}: head is not refused: {head:?}");
                };
                let chain = nest_rs_core::error_message(&head);
                assert!(
                    chain.ends_with(&format!("S3: the object's {what} {}", crate::error::UNREAD)),
                    "{name}: {chain}"
                );
                let printed = nest_rs_testing::printed(&head);
                assert!(!printed.contains(MARK), "{name}: {printed}");
                assert!(!printed.contains("caf"), "{name}: {printed}");
                assert!(!printed.contains("csv"), "{name}: {printed}");

                let bytes = storage
                    .get_bytes("k")
                    .await
                    .unwrap_or_else(|e| panic!("{name}: get_bytes: {e:?}"));
                assert!(bytes.is_empty(), "{name}");
                let streamed: Vec<Bytes> = storage
                    .get_stream("k")
                    .await
                    .unwrap_or_else(|e| panic!("{name}: get_stream: {e:?}"))
                    .try_collect()
                    .await
                    .unwrap_or_else(|e| panic!("{name}: get_stream: {e:?}"));
                assert!(streamed.iter().all(Bytes::is_empty), "{name}");
            }
        }
    }

    /// `list` reads a listing and `delete` no object: neither meets the header
    /// `head` cannot read.
    #[tokio::test]
    async fn an_object_whose_headers_are_not_read_is_still_listed_and_deleted() {
        for name in ["x-amz-meta-zzqx", "content-type", "cache-control"] {
            let storage = Storage::dialing(
                s3_at("https://s3.test", Surface::Closed),
                AnsweringRaw(name, CAFE),
            );
            storage.head("k").await.expect_err("its header is not read");
            let listed: Vec<String> = storage
                .list("")
                .map_ok(|entry| entry.key)
                .try_collect()
                .await
                .unwrap_or_else(|e| panic!("{name}: list: {e:?}"));
            assert_eq!(listed, ["k"], "{name}");
            storage
                .delete("k")
                .await
                .unwrap_or_else(|e| panic!("{name}: delete: {e:?}"));
        }
    }

    /// A tab is visible ASCII to object_store: a value holding one reads as
    /// the store sent it.
    #[tokio::test]
    async fn an_object_answered_with_a_tab_in_a_header_it_reads_returns_it_as_sent() {
        type Read = fn(&ObjectMetadata) -> Option<&str>;
        let cases: [(&str, &[u8], Read); 3] = [
            ("x-amz-meta-k", b"a\tb", |meta| {
                meta.user_metadata.get("k").map(String::as_str)
            }),
            ("content-type", b"text/csv;\tq=1", |meta| {
                meta.content_type.as_deref()
            }),
            ("cache-control", b"private,\tno-cache", |meta| {
                meta.cache_control.as_deref()
            }),
        ];
        for (name, sent, read) in cases {
            let storage = Storage::dialing(
                s3_at("https://s3.test", Surface::Closed),
                AnsweringRaw(name, sent),
            );
            let meta = storage
                .head("k")
                .await
                .expect("a tab reads")
                .expect("the object is answered");
            assert_eq!(read(&meta).map(str::as_bytes), Some(sent), "{name}");
            storage.get_bytes("k").await.expect("a tab reads");
        }
    }

    #[tokio::test]
    async fn an_object_answered_with_a_header_this_client_returns_none_of_is_read_whatever_it_holds()
     {
        for name in [
            "content-disposition",
            "content-encoding",
            "content-language",
        ] {
            let storage = Storage::dialing(
                s3_at("https://s3.test", Surface::Closed),
                AnsweringRaw(name, CAFE),
            );
            let head = storage.head("k").await;
            let Ok(Some(meta)) = head else {
                panic!("{name}: head is not read: {head:?}");
            };
            assert_eq!(meta.byte_size, 0, "{name}");
            assert!(meta.user_metadata.is_empty(), "{name}");
            let bytes = storage.get_bytes("k").await;
            assert!(
                bytes.as_ref().is_ok_and(Bytes::is_empty),
                "{name}: {bytes:?}"
            );
            assert!(storage.get_stream("k").await.is_ok(), "{name}");
        }
    }

    #[tokio::test]
    async fn a_request_inside_a_unit_carries_its_trace_and_one_outside_none() {
        let heard = Heard::default();
        let storage = Storage::dialing(s3_at("https://s3.test", Surface::Closed), heard.clone());
        let unit = nest_rs_core::Correlation::minted(None);

        let absent = || async { storage.head("k").await.expect("a 404 answers").is_none() };
        assert!(nest_rs_core::with_request_scope(None, unit.clone(), absent()).await);
        assert!(absent().await);

        let heard = heard.0.lock().expect("the heard").clone();
        let [Some(inside), None] = heard.as_slice() else {
            panic!("a traceparent inside the unit alone: {heard:?}");
        };
        let inside = nest_rs_core::TraceParent::parse(inside).expect("a traceparent");
        assert_eq!(inside.trace_id, unit.trace_id(), "the unit's trace");
        assert_ne!(inside.parent_id, unit.span_id(), "a span of its own");
    }

    /// An upload's source that fails the test the moment it is polled.
    fn unpolled() -> impl futures_util::Stream<Item = std::io::Result<Bytes>> + Send {
        futures_util::stream::poll_fn(|_| -> std::task::Poll<Option<std::io::Result<Bytes>>> {
            panic!("the source was polled before its `Put` was refused")
        })
    }

    #[tokio::test]
    async fn an_upload_no_header_carries_reaches_no_store() {
        let heard = Heard::default();
        let s3 = Storage::dialing(s3_at("https://s3.test", Surface::Closed), heard.clone());
        let memory = memory().await;

        for (put, argument) in [
            (
                Put::new("text/html\r\nx-injected: yes"),
                "Put::content_type",
            ),
            (
                Put::new("text/csv").with_user_metadata([("work space", "v")]),
                "Put::user_metadata",
            ),
            (
                Put::new("text/csv").with_user_metadata([("k", "a\r\nb")]),
                "Put::user_metadata",
            ),
        ] {
            for storage in [&s3, &memory] {
                for refused in [
                    storage.put_bytes("k", "body", &put).await,
                    storage.put_stream("k", &put, unpolled()).await,
                    storage
                        .presign_put("k", &put, Duration::from_secs(60))
                        .await
                        .map(drop),
                ] {
                    let refused = refused.expect_err("no header carries it");
                    assert!(
                        matches!(
                            refused,
                            StorageError::InvalidArgument { argument: a, .. } if a == argument
                        ),
                        "{put:?}: {refused:?}"
                    );
                }
            }
        }
        assert!(
            heard.0.lock().expect("the heard").is_empty(),
            "nothing reached S3"
        );
        assert_eq!(memory.head("k").await.expect("memory answers"), None);
    }

    /// An S3 double refusing every connection once it has held its thread for
    /// as long as it says.
    #[derive(Debug, Clone)]
    struct RefusingAfter(Duration);

    impl HttpConnector for RefusingAfter {
        fn connect(&self, _options: &ClientOptions) -> object_store::Result<HttpClient> {
            Ok(HttpClient::new(self.clone()))
        }
    }

    #[async_trait::async_trait]
    impl HttpService for RefusingAfter {
        async fn call(&self, _request: HttpRequest) -> Exchanged {
            std::thread::sleep(self.0);
            Err(HttpError::new(
                HttpErrorKind::Connect,
                std::io::Error::from(std::io::ErrorKind::ConnectionRefused),
            ))
        }
    }

    /// object_store's retry window reads the real clock, which moves only
    /// while an attempt holds the thread; the budget reads the paused one,
    /// which moves only in the backoffs between attempts. A loaded machine
    /// lengthens the attempts, so it closes the window sooner and never brings
    /// the cut nearer.
    #[tokio::test(start_paused = true)]
    async fn a_call_whose_attempts_keep_failing_ends_on_their_cause_before_the_budget() {
        let budget = Duration::from_secs(1);
        let storage = Storage::dialing(
            StorageConfig {
                operation_timeout: budget,
                ..s3_at("https://s3.test", Surface::Closed)
            },
            RefusingAfter(budget / 10),
        );
        let refused = storage
            .head("k")
            .await
            .expect_err("every attempt is refused");
        let chain = nest_rs_core::error_message(&refused);
        assert!(
            !chain.contains(&cut_at(budget))
                && chain.contains("could not connect: connection refused"),
            "{chain}"
        );
    }

    type Call = fn(Storage) -> futures_util::future::BoxFuture<'static, Result<()>>;

    /// Every call that waits on S3, each on a store of its own, since a second
    /// connection made on a stopped clock races the clock's jump.
    const CALLS: [(&str, Call); 7] = [
        ("head", |s| {
            Box::pin(async move { s.head("k").await.map(drop) })
        }),
        ("get_bytes", |s| {
            Box::pin(async move { s.get_bytes("k").await.map(drop) })
        }),
        ("get_stream", |s| {
            Box::pin(async move { s.get_stream("k").await.map(drop) })
        }),
        ("list", |s| {
            Box::pin(async move {
                use futures_util::StreamExt;
                s.list("").next().await.transpose().map(drop)
            })
        }),
        ("put_bytes", |s| {
            Box::pin(async move {
                s.put_bytes("k", Bytes::new(), &Put::new("text/plain"))
                    .await
            })
        }),
        ("put_stream", |s| {
            Box::pin(async move {
                s.put_stream("k", &Put::new("text/plain"), futures_util::stream::empty())
                    .await
            })
        }),
        ("delete", |s| Box::pin(async move { s.delete("k").await })),
    ];

    /// The client is opened before the clock is read, so what the call waits is
    /// the budget alone, but for its dial, made before the clock stops.
    #[tokio::test]
    async fn every_call_s3_never_answers_fails_at_the_operation_budget_naming_it() {
        let budget = StorageConfig::default().operation_timeout;
        for (name, call) in CALLS {
            let storage = Storage::unproved(s3_at(&silent_store().await, Surface::Open));
            let sent = tokio::time::Instant::now();
            let refused = tokio::time::timeout(budget * 2, call(storage))
                .await
                .unwrap_or_else(|_| panic!("{name}: no answer within twice the budget"))
                .expect_err("a store that never answers returns nothing");
            let chain = nest_rs_core::error_message(&refused);
            let waited = sent.elapsed();
            assert!(waited >= budget, "{name}: {waited:?}");
            assert!(chain.contains(&cut_at(budget)), "{name}: {chain}");
            tokio::time::resume();
        }
    }

    // `Body::from_bytes_stream` fed from `get_stream` needs `E: Into<std::io::Error>`.
    #[test]
    fn a_storage_error_converts_into_io_error_so_streams_compose() {
        let io: std::io::Error = StorageError::PlaintextEndpoint {
            endpoint: "http://x".into(),
        }
        .into();
        assert!(io.to_string().contains("plain HTTP"));
    }
}
