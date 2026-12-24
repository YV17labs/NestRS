//! [`Checkpoint`] — progress a job keeps across its retries and redeliveries —
//! and [`CheckpointStore`], what a backend implements to keep it.
//!
//! A backend reads a job's state when the delivery starts; this crate remembers
//! every save made through the delivery, so an attempt run again inside one
//! delivery reads what the attempt before it saved.
//!
//! The backend lets a job's checkpoint go in the step that ends the job
//! ([`Disposition`](crate::Disposition)); a retry keeps it.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use async_trait::async_trait;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::backend::bounded;
use crate::job_cipher::{CHECKPOINT, JobCipher, written};
use crate::{JobError, QueueError, QueueName};

/// Where a backend keeps one job's checkpoint — keyed by the job's
/// [`JobId`](crate::JobId), so every delivery of the job reads the same one.
///
/// The port waits [`BACKEND_TIMEOUT`](crate::BACKEND_TIMEOUT) for each call's
/// answer, then drops the call: bound each round trip well inside it.
///
/// **On failure**, the attempt fails, retryably: an `Err`, a call silent past
/// the net ([`QueueError::Unanswered`]) and a panic ([`QueueError::Panicked`],
/// filed once at `error`) alike.
#[async_trait]
pub trait CheckpointStore: Send + Sync + 'static {
    /// The state saved for the job before this delivery started, if any.
    async fn load(&self) -> Result<Option<Value>, QueueError>;

    /// Replace the job's saved state. It lasts through the job's retries and a
    /// redelivery after a crash, and goes when the job does.
    async fn save(&self, state: Value) -> Result<(), QueueError>;
}

/// One delivery's checkpoint, handed to the decorator-emitted handler: the
/// backend's store, and the latest state read or saved through it.
pub struct CheckpointCell {
    store: Arc<dyn CheckpointStore>,
    /// The job's queue, which a store silent past the net is reported on.
    queue: QueueName,
    /// What an encrypted job's state is stored under; empty for a clear job.
    cipher: OnceLock<JobCipher>,
    /// `None` until the store was read; then the latest state, saved or loaded.
    latest: Mutex<Option<Option<Value>>>,
}

impl CheckpointCell {
    pub(crate) fn new(store: Arc<dyn CheckpointStore>, queue: QueueName) -> Self {
        Self {
            store,
            queue,
            cipher: OnceLock::new(),
            latest: Mutex::new(None),
        }
    }

    /// Store the state as the job's payload is stored, under `cipher`.
    pub(crate) fn encrypt_with(&self, cipher: JobCipher) {
        self.cipher.get_or_init(|| cipher);
    }

    async fn load(&self) -> Result<Option<Value>, QueueError> {
        let cached = self
            .latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(latest) = cached {
            return Ok(latest);
        }
        let mut loaded = bounded(&self.queue, "CheckpointStore::load", async {
            self.store.load().await
        })
        .await?;
        if let (Some(cipher), Some(stored)) = (self.cipher.get(), &loaded) {
            loaded = Some(cipher.decrypt(CHECKPOINT, stored)?);
        }
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(loaded.clone());
        Ok(loaded)
    }

    async fn save(&self, state: Value) -> Result<(), QueueError> {
        let stored = match self.cipher.get() {
            Some(cipher) => cipher.encrypt(CHECKPOINT, &state)?,
            None => state.clone(),
        };
        bounded(&self.queue, "CheckpointStore::save", async {
            self.store.save(stored).await
        })
        .await?;
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(Some(state));
        Ok(())
    }
}

/// A job's progress: what earlier attempts saved, and a save for this one.
///
/// A `#[process]` parameter, recognised by its type:
///
/// ```
/// # use anyhow::Result;
/// # use nest_rs_core::{injectable, input};
/// # use nest_rs_queue::{Checkpoint, ProcessMethod, processor, queue};
/// # #[input]
/// # #[derive(Clone)]
/// # pub struct ImportCommand { pub rows: u32 }
/// # #[input]
/// # #[derive(Clone)]
/// # pub struct ImportProgress { pub row: u32 }
/// # #[queue(name = "imports", job = ImportCommand)]
/// # pub struct ImportsQueue;
/// # #[injectable]
/// # #[derive(Default)]
/// # pub struct ImportsProcessor;
/// # #[processor]
/// # impl ImportsProcessor {
/// #[process(queue = ImportsQueue, transactional = false)]
/// async fn import(&self, job: ImportCommand, mut checkpoint: Checkpoint<ImportProgress>) -> Result<()> {
///     let start = checkpoint.get().map_or(0, |progress| progress.row);
///     // … import rows from `start`, saving every batch:
/// #   let row = start + job.rows;
///     checkpoint.save(ImportProgress { row }).await?;
/// #   Ok(())
/// }
/// # }
/// # let import = nest_rs_core::inventory::iter::<ProcessMethod>()
/// #     .find(|method| method.name() == "ImportsProcessor::import");
/// # assert_eq!(import.map(|method| method.options().checkpoint()), Some(true));
/// ```
///
/// It lasts through the job's retries and through a redelivery after the
/// replica holding the job died, and is cleared when the job completes,
/// dead-letters or is cancelled. The method must declare
/// `transactional = false`: a checkpoint is saved at once, so a rolled-back
/// attempt's retry would resume past work that was undone. An encrypted job's is
/// stored encrypted, under the key its payload names.
pub struct Checkpoint<S> {
    cell: Arc<CheckpointCell>,
    state: Option<S>,
}

impl<S> Checkpoint<S>
where
    S: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    /// The latest state saved for this job — by this attempt, an earlier one,
    /// or a replica that died holding it.
    pub fn get(&self) -> Option<&S> {
        self.state.as_ref()
    }

    /// Save `state` for this job, at once and outside any transaction. A later
    /// [`get`](Self::get) returns it, and so does the job's next attempt.
    ///
    /// Fails with [`QueueError::ClearSecret`] for a state holding a `Secret` in a
    /// job that is not encrypted, with [`QueueError::TooLarge`] for one past
    /// [`Jobs::MAX_JOB_LEN`](crate::Jobs::MAX_JOB_LEN), with
    /// [`QueueError::Unanswered`] when the store
    /// does not answer within [`BACKEND_TIMEOUT`](crate::BACKEND_TIMEOUT), and with
    /// [`QueueError::Panicked`] when it panicked answering; returned with `?`,
    /// each fails the attempt, retryably, like any error the method returns.
    pub async fn save(&mut self, state: S) -> Result<(), QueueError> {
        let encrypted = self.cell.cipher.get().is_some();
        let value = written(&self.cell.queue, encrypted, &state)?;
        self.cell.save(value).await?;
        self.state = Some(state);
        Ok(())
    }
}

/// Read the delivery's latest checkpoint for the handler — emitted by the
/// decorator, which runs it before the method.
///
/// A backend that could not be read is retryable, like any transient fault; a
/// saved state that does not decrypt, or no longer decodes as `S`, is not, since
/// every attempt would read the same bytes.
pub async fn open_checkpoint<S>(
    cell: Option<&Arc<CheckpointCell>>,
    queue: &str,
) -> Result<Checkpoint<S>, JobError>
where
    S: Serialize + DeserializeOwned + Send + Sync + 'static,
{
    let Some(cell) = cell else {
        return Err(JobError::abort(format!(
            "a job from queue `{queue}` reached a method taking a `Checkpoint`, and its \
             delivery carries no checkpoint store"
        )));
    };
    let state = match cell.load().await {
        // Said without the value: a checkpoint is the job's own data.
        Ok(Some(saved)) => Some(serde_json::from_value(saved).map_err(|error| {
            JobError::abort(format!(
                "the checkpoint saved for a job from queue `{queue}` does not decode: {}",
                nest_rs_core::DecodeError::new(&error),
            ))
        })?),
        Ok(None) => None,
        Err(error @ QueueError::Encryption { .. }) => return Err(JobError::abort(error)),
        Err(error) => return Err(JobError::retry(error)),
    };
    Ok(Checkpoint {
        cell: Arc::clone(cell),
        state,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    /// A store answering from memory, counting how often it is read.
    #[derive(Default)]
    struct MemoryStore {
        saved: Mutex<Option<Value>>,
        loads: AtomicUsize,
    }

    #[async_trait]
    impl CheckpointStore for MemoryStore {
        async fn load(&self) -> Result<Option<Value>, QueueError> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            Ok(self.saved.lock().expect("lock").clone())
        }

        async fn save(&self, state: Value) -> Result<(), QueueError> {
            *self.saved.lock().expect("lock") = Some(state);
            Ok(())
        }
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Progress {
        row: u32,
    }

    fn imports() -> QueueName {
        QueueName::new("imports").expect("a valid name")
    }

    #[tokio::test]
    async fn a_second_attempt_in_one_delivery_reads_the_first_attempts_save() {
        let store = Arc::new(MemoryStore::default());
        *store.saved.lock().expect("lock") = Some(json!({ "row": 1 }));
        let cell = Arc::new(CheckpointCell::new(store.clone(), imports()));

        let mut first = open_checkpoint::<Progress>(Some(&cell), "imports")
            .await
            .expect("opens");
        assert_eq!(first.get(), Some(&Progress { row: 1 }));
        first.save(Progress { row: 7 }).await.expect("saves");

        let second = open_checkpoint::<Progress>(Some(&cell), "imports")
            .await
            .expect("opens");
        assert_eq!(second.get(), Some(&Progress { row: 7 }));
        assert_eq!(
            store.loads.load(Ordering::SeqCst),
            1,
            "the store is read once per delivery"
        );
    }

    #[tokio::test]
    async fn a_saved_state_that_no_longer_decodes_aborts_rather_than_retries() {
        let store = Arc::new(MemoryStore::default());
        *store.saved.lock().expect("lock") = Some(json!("not a progress"));
        let cell = Arc::new(CheckpointCell::new(store, imports()));

        let Err(error) = open_checkpoint::<Progress>(Some(&cell), "imports").await else {
            panic!("a state that does not decode must not open");
        };
        assert!(!error.retryable, "every attempt would read the same bytes");
    }

    #[tokio::test]
    async fn a_method_taking_a_checkpoint_without_a_store_is_refused_by_name() {
        let Err(error) = open_checkpoint::<Progress>(None, "imports").await else {
            panic!("no store, no checkpoint");
        };
        assert!(!error.retryable);
        assert!(error.to_string().contains("imports"), "{error}");
    }
}
