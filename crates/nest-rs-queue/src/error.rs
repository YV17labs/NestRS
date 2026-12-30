//! Typed errors for the queue port: [`QueueError`], what a caller of the port
//! gets back — a push, a cancel, a checkpoint save — and [`JobError`], what a
//! job attempt reports to its backend.

use nest_rs_encryption::EncryptionError;
use thiserror::Error;

use crate::capability::unsupported;
use crate::{BACKEND_TIMEOUT, Capability, JobId, Jobs, PushOptions, PushReceipt, QueueName};

/// A failure of a queue operation: a push, a cancel, or a checkpoint save.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum QueueError {
    /// A job, or a checkpoint's state, could not be converted to or from JSON:
    /// said by where and what kind, never by the value serde would quote.
    #[error("failed to convert the queue value to or from JSON")]
    Serialize(#[source] nest_rs_core::DecodeError),
    /// The backend rejected or failed the operation. Its own failure is the
    /// `source`, kept opaque so the port names no backend.
    #[error("the queue backend failed")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The backend did not answer a call within [`BACKEND_TIMEOUT`], and the
    /// port stopped waiting.
    ///
    /// Not answering is not refusing: the backend may still carry the call out,
    /// so a caller that pushes again enqueues the job twice, unless the push
    /// carries a unique key.
    #[error(
        "the queue backend did not answer `{call}` on queue `{queue}` within {timeout:?}, and the \
         port stopped waiting — the backend may still carry the call out once it answers",
        timeout = BACKEND_TIMEOUT,
    )]
    Unanswered {
        /// The queue the call was made for.
        queue: QueueName,
        /// The backend method that did not answer, named by its trait —
        /// `JobProducer::enqueue`, `CheckpointStore::save`.
        call: &'static str,
    },
    /// The backend panicked answering a call, and the port stopped waiting on
    /// it. The panic is filed once at `error` on `nest_rs::queue`, never carried
    /// here.
    ///
    /// As for [`Unanswered`](Self::Unanswered), the backend may have carried the
    /// call out before it unwound.
    #[error(
        "the queue backend panicked answering `{call}` on queue `{queue}`, and the port stopped \
         waiting — the backend may have carried the call out before it unwound"
    )]
    Panicked {
        /// The queue the call was made for.
        queue: QueueName,
        /// The backend method that panicked, named by its trait —
        /// `JobProducer::enqueue`, `CheckpointStore::save`.
        call: &'static str,
    },
    /// The operation needs a capability its backend does not declare, and was
    /// refused before the backend saw it.
    #[error("{}", unsupported(*capability, backend, None))]
    Unsupported {
        /// What the operation needs.
        capability: Capability,
        /// The backend that does not provide it.
        backend: &'static str,
    },
    /// A queue name outside the rule [`QueueName`] states, said by what it
    /// breaks and never by the name, which a raw push takes from its caller.
    #[error(
        "invalid queue name: {reason} — a queue name takes 1 to {max} ASCII letters, digits, \
         `_`, `.` or `-`: `:` separates the levels of a backend's keys, and whitespace would \
         reach a log field or a metric label",
        max = QueueName::MAX_LEN,
    )]
    InvalidQueueName {
        /// Which part of the rule it broke.
        reason: &'static str,
    },
    /// A unique key no backend could enqueue.
    #[error(
        "invalid unique key: {reason} — a unique key is 1 to {max} bytes with no control character",
        max = PushOptions::MAX_UNIQUE_KEY_LEN,
    )]
    InvalidUniqueKey {
        /// Which part of the rule it broke.
        reason: &'static str,
    },
    /// A job id no push could have minted — see [`JobId::parse`] — said by
    /// what it is, never by the text, which its caller may have read anywhere.
    #[error("invalid job id: {reason} — a job id is a UUID v7, as a push mints it")]
    InvalidJobId {
        /// What the text is instead.
        reason: &'static str,
    },
    /// A push under a unique key another job on the same queue still holds.
    ///
    /// The push filed nothing. The key is held while its job is pending or
    /// running, and is free again once that job completes, dead-letters or is
    /// cancelled — [`cancel_unique`](crate::Jobs::cancel_unique)
    /// frees it while the job waits. It names the job holding the key, never
    /// the key, which a push most often reads off its payload.
    #[error(
        "the push's unique key on queue `{queue}` is held by job `{holder}`, which is still \
         pending or running — the push was refused and filed nothing"
    )]
    UniqueKeyHeld {
        /// The queue the push named.
        queue: QueueName,
        /// The job holding it.
        holder: JobId,
    },
    /// A push of many failed after the backend accepted some of its calls.
    ///
    /// `receipts` names the jobs of every call the backend accepted, in input
    /// order: they are queued and will run. `source` is the failure of the call
    /// that stopped the push, some of whose jobs may be queued too. A push
    /// failing at its first call returns that failure itself.
    #[error(
        "the queue backend accepted {} job(s) of the push before a call failed; their receipts \
         are on the error, and the jobs of the failed call may be queued too",
        receipts.len(),
    )]
    PartiallyQueued {
        /// The jobs the backend accepted, in input order.
        receipts: Vec<PushReceipt>,
        /// Why the push stopped.
        #[source]
        source: Box<QueueError>,
    },
    /// Options no push could honour: together (a unique key on `push_many`), or
    /// at all on this backend's storage — the `reason` says which.
    #[error("invalid push options: {reason}")]
    InvalidOptions {
        /// Why they were refused.
        reason: &'static str,
    },
    /// The unit the push ran in keeps an outbox, and it refused the job's
    /// record — or, for a cancel, its removal: nothing was kept, and the unit
    /// cannot commit.
    #[error("the unit's outbox refused the job's record")]
    Outbox(#[source] nest_rs_database::OutboxError),
    /// A payload or a checkpoint holding a `Secret`, for a queue that stores what
    /// it is handed in clear.
    #[error(
        "the value holds a `Secret`, and queue `{queue}` stores what it is handed in clear: \
         declare the queue `encrypted`, or push what its handler reads the secret with"
    )]
    ClearSecret {
        /// The queue the value was for.
        queue: QueueName,
    },
    /// A payload or a checkpoint of more JSON than a queue stores of one job,
    /// [`Jobs::MAX_JOB_LEN`].
    #[error(
        "the value takes {bytes} bytes of JSON, and queue `{queue}` stores {max} of one job at \
         most: keep what is large in the storage or a table, and push its key",
        max = Jobs::MAX_JOB_LEN,
    )]
    TooLarge {
        /// The queue the value was for.
        queue: QueueName,
        /// What the value takes.
        bytes: usize,
    },
    /// What an encrypted queue stores of a job was not encrypted, or not read
    /// back: no key is set, or what is stored is not what was encrypted there.
    #[error("failed to encrypt or decrypt what queue `{queue}` stores")]
    Encryption {
        /// The job's queue.
        queue: QueueName,
        /// Why.
        #[source]
        source: EncryptionError,
    },
}

/// A serde failure as the port reports one, without the value it quoted: a
/// driver's `?` on its own decode takes this conversion.
impl From<serde_json::Error> for QueueError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialize(nest_rs_core::DecodeError::new(&error))
    }
}

impl QueueError {
    /// Wrap a backend's own failure as [`QueueError::Backend`], without this
    /// crate naming its type — `storage.push(job).await.map_err(QueueError::backend)?`.
    pub fn backend<E>(source: E) -> Self
    where
        E: std::error::Error + Send + Sync + 'static,
    {
        Self::Backend(Box::new(source))
    }
}

/// A job failure classified for the retry budget.
///
/// A **retryable** failure ([`retry`](JobError::retry)) is a transient fault —
/// the `#[process]` method returning `Err`, unless it says otherwise — that
/// another attempt might clear. A **non-retryable** failure
/// ([`abort`](JobError::abort)) is *deterministic* — an unsupported
/// wire-format version, an undeserializable payload, a missing provider, a
/// client error (a [`Problem`](nest_rs_core::Problem) with a `4xx` other than
/// `408` and `429`) — and another attempt would fail identically, so the
/// attempt dead-letters at once instead of spending the budget on it. A method
/// returning a `JobError` keeps the disposition it chose.
#[non_exhaustive]
pub struct JobError {
    /// Whether another attempt could clear the failure.
    pub retryable: bool,
    /// The underlying error, for the log and the backend's dead-letter record.
    pub source: Box<dyn std::error::Error + Send + Sync>,
    /// Structured detail the failure carried, when it had any — the per-field
    /// errors of a job the rules of its type refused, logged as `errors`.
    pub details: Option<serde_json::Value>,
    /// The seconds the failure's [`Problem`](nest_rs_core::Problem) asked the
    /// next attempt to wait.
    pub(crate) retry_after_secs: Option<u32>,
}

impl JobError {
    /// A **retryable** failure: a transient fault worth another attempt, held
    /// back at least the wait a [`Problem`](nest_rs_core::Problem) in its chain
    /// asks ([`with_retry_after`](nest_rs_core::Problem::with_retry_after)).
    ///
    /// Boxed by [`nest_rs_core::boxed_error`], so an `anyhow::Error` keeps every
    /// link of its chain, and a decode failure inside it never quotes the value.
    pub fn retry(source: impl Into<Box<dyn std::error::Error + Send + Sync>> + 'static) -> Self {
        let source = nest_rs_core::boxed_error(source);
        let asked = nest_rs_core::__private::find_in_chain::<nest_rs_core::Problem>(&*source);
        Self {
            retryable: true,
            retry_after_secs: asked.and_then(nest_rs_core::Problem::retry_after),
            source,
            details: None,
        }
    }

    /// A **non-retryable** failure: deterministic, so another attempt would fail
    /// identically — the attempt dead-letters at once. Boxed as
    /// [`retry`](Self::retry) boxes.
    pub fn abort(source: impl Into<Box<dyn std::error::Error + Send + Sync>> + 'static) -> Self {
        Self {
            retryable: false,
            source: nest_rs_core::boxed_error(source),
            details: None,
            retry_after_secs: None,
        }
    }

    /// The failure of a job that ran fine and whose unit of work could not
    /// honour it — a transaction that could not be committed, or one whose
    /// handle outlived the attempt — retryable only when the driver says so.
    pub fn unhonoured(unhonoured: nest_rs_database::UnhonouredError) -> Self {
        Self {
            retryable: unhonoured.retryable,
            source: Box::new(unhonoured),
            details: None,
            retry_after_secs: None,
        }
    }

    /// Whether the attempt's commit was not confirmed, so what it wrote
    /// may have landed
    /// ([`UnhonouredError::IN_DOUBT`](nest_rs_database::UnhonouredError::IN_DOUBT)).
    pub(crate) fn is_in_doubt(&self) -> bool {
        nest_rs_database::__private::is_in_doubt(&*self.source)
    }

    /// Attach structured detail to a failure — what a rejected pipe knows about
    /// *which* field failed.
    pub fn with_details(mut self, details: Option<serde_json::Value>) -> Self {
        self.details = details;
        self
    }
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, f)
    }
}

impl std::fmt::Debug for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobError")
            .field("retryable", &self.retryable)
            .field("source", &self.source)
            .field("details", &self.details)
            .field("retry_after_secs", &self.retry_after_secs)
            .finish()
    }
}

impl std::error::Error for JobError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.source)
    }
}

/// A backend declaring job cancellation without implementing the removal it
/// needs — a driver defect, reported as one.
#[derive(Debug, thiserror::Error)]
#[error(
    "the `{backend}` queue backend declares job cancellation and does not implement \
     `JobProducer::{method}` — a backend implements what each capability it declares needs"
)]
pub(crate) struct Unimplemented {
    pub(crate) backend: &'static str,
    pub(crate) method: &'static str,
}

/// A call the worker made to its backend that did not answer `Ok`: the
/// backend's own error, no answer within the port's net, or a panic — filed
/// where it was contained, and treated as no answer.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CallFailed {
    #[error("{}", nest_rs_core::error_message(.0))]
    Erred(QueueError),
    #[error("no answer within the port's net of {0:?}")]
    Unanswered(std::time::Duration),
    #[error("the backend panicked answering")]
    Panicked,
}

/// The failure of a payload that does not decode as the job type of the queue
/// it came from — deterministic, since the same bytes never decode on a retry.
/// Said by where and what kind ([`DecodeError`](nest_rs_core::DecodeError)),
/// inside the payload when the report is located, never by the value.
pub fn undecodable(queue: &str, error: &nest_rs_core::DecodeError) -> JobError {
    JobError::abort(match error.path() {
        Some(path) => format!("failed to deserialize job for queue `{queue}` at `{path}`: {error}"),
        None => format!("failed to deserialize job for queue `{queue}`: {error}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal of what a caller handed the port says it by kind: no reader —
    /// `error_message`, a `{:?}`, a `main` returning it — prints the value.
    #[test]
    fn no_refusal_of_a_callers_value_prints_it() {
        let marked = "zzqx-sk_live";
        let decoded = serde_json::from_str::<u64>(&format!("\"{marked}\""));
        for refused in [
            JobId::parse(marked).expect_err("no UUID"),
            JobId::parse(&format!("{marked}-9f0c1f6e-1d2b-4c3a-8e7f-2a1b3c4d5e6f"))
                .expect_err("no UUID"),
            QueueName::new(format!("{marked}:audio")).expect_err("a `:`"),
            QueueName::new(format!("{marked}{}", "x".repeat(QueueName::MAX_LEN)))
                .expect_err("too long"),
            QueueError::from(decoded.expect_err("not a number")),
        ] {
            let printed = nest_rs_testing::printed(&refused);
            assert!(!printed.contains(marked), "{printed}");
        }
    }

    /// The commit of an atomic block, below whatever the job made of it: a
    /// disposition it chose, or a detail of its own that hides the cause from an answer.
    #[test]
    fn a_job_holding_a_commit_in_doubt_is_in_doubt_though_it_asks_for_a_retry() {
        use nest_rs_core::__private::OpaqueCause;
        use nest_rs_database::{AtomicError, UnhonouredError};

        for (why, in_doubt) in [
            (UnhonouredError::IN_DOUBT, true),
            (UnhonouredError::retryable("a conflict"), false),
        ] {
            let block = || AtomicError::Database(Box::new(why));
            let context = nest_rs_core::anyhow::Error::new(block()).context("the ledger failed");
            let opaque = OpaqueCause::because("the ledger failed", block());
            for met in [JobError::retry(context), JobError::retry(opaque)] {
                assert_eq!(met.is_in_doubt(), in_doubt, "{met:?}");
            }
        }
    }

    #[test]
    fn a_serde_failure_says_where_it_stopped_in_its_sentence_and_names_no_path() {
        let decoded = serde_json::from_str::<u64>("\"zzqx\"").expect_err("not a number");
        let QueueError::Serialize(report) = QueueError::from(decoded) else {
            panic!("a serde failure is the port's `Serialize`");
        };
        assert_eq!(report.path(), None);
        assert_eq!(
            report.to_string(),
            "invalid type: a string, expected u64 at line 1 column 6"
        );
    }
}
