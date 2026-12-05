//! [`SqsError`] — what opening the client and calling SQS fail with, naming
//! the call and SQS's own code, never a payload or a credential.

use std::time::Duration;

/// A failure of this crate: the client's opening, or one call to SQS.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SqsError {
    /// The config refused what the client cannot honour.
    #[error(transparent)]
    Config(#[from] nest_rs_config::ConfigError),
    /// The HTTPS client could not be built over the trust store.
    #[error("the SQS client's TLS could not be set up: {0}")]
    Tls(String),
    /// Neither the config nor the AWS default chain names a region.
    #[error(
        "no AWS region is set: set {var}, or AWS_REGION, or a region in the shared AWS profile"
    )]
    NoRegion {
        /// The variable naming the region.
        var: String,
    },
    /// A call to SQS failed.
    #[error("SQS {call} failed: {reason}")]
    Call {
        /// The call, as SQS's API names it.
        call: &'static str,
        /// SQS's code and message, or the transport's failure.
        reason: String,
        /// SQS's error code, when it answered one.
        code: Option<String>,
    },
    /// A queue the app reads or writes does not exist.
    #[error(
        "the SQS queue `{queue}` does not exist: create it — and its dead-letter queue \
         `{queue}-dlq` — before the app starts, since a queue's attributes belong to the \
         deployment; a worker creates the queues it consumes only when the queue binding's \
         `CREATE_QUEUES` is set"
    )]
    NoQueue {
        /// The queue's name as SQS knows it, the client's prefix prepended.
        queue: String,
    },
    /// A queue a listener reads does not exist.
    #[error(
        "the SQS queue `{queue}` that `{listener}` listens on does not exist: create it — with \
         the redrive policy bounding its redeliveries — before the app starts; NestRS creates no \
         queue, whose attributes belong to the deployment"
    )]
    NoListenedQueue {
        /// The queue's name as SQS knows it, the client's prefix prepended.
        queue: String,
        /// The listener, as an app writes its type.
        listener: String,
    },
    /// A listener's own setting is outside the range every listener takes.
    #[error("`{listener}::{constant}` is outside the range an SQS listener takes: {why}")]
    ListenerSetting {
        /// The listener, as an app writes its type.
        listener: String,
        /// The constant it declares.
        constant: &'static str,
        /// Why a value past that end cannot work.
        why: &'static str,
    },
    /// A queue's name, its prefix prepended, is one SQS refuses.
    #[error("the SQS queue name `{queue}` is refused: {why}")]
    QueueName {
        /// The name SQS would be asked for, its prefix prepended.
        queue: String,
        /// Why SQS refuses it.
        why: &'static str,
    },
    /// The lease is too short for its renewal to land before it lapses.
    #[error(
        "the lease, {lease:?}, is too short to renew within the SQS call budget, {budget:?}: \
         a renewal sent a third into the lease could land after it lapsed — raise {lease_var} \
         or lower {budget_var}"
    )]
    BudgetPastLease {
        /// The longest one call waits.
        budget: Duration,
        /// The lease configured.
        lease: Duration,
        /// The lease's variable.
        lease_var: String,
        /// The budget's variable.
        budget_var: String,
    },
}

impl SqsError {
    /// The failure of `call`, as the SDK reported it: SQS's code and message
    /// when it answered, the transport's failure otherwise.
    pub(crate) fn call<E, R>(call: &'static str, error: &aws_sdk_sqs::error::SdkError<E, R>) -> Self
    where
        E: aws_sdk_sqs::error::ProvideErrorMetadata + std::error::Error + 'static,
        R: std::fmt::Debug,
    {
        use aws_sdk_sqs::error::ProvideErrorMetadata;

        let code = error.code().map(str::to_owned);
        let reason = match (error.code(), error.message()) {
            (Some(code), Some(message)) => format!("{code}: {message}"),
            (Some(code), None) => code.to_owned(),
            _ => aws_sdk_sqs::error::DisplayErrorContext(error).to_string(),
        };
        Self::Call { call, reason, code }
    }

    /// SQS's error code, when the failure is a call SQS answered.
    #[cfg_attr(
        not(any(feature = "queue", feature = "listener")),
        expect(dead_code, reason = "the queue binding reads a refusal's code")
    )]
    pub(crate) fn code(&self) -> Option<&str> {
        match self {
            Self::Call { code, .. } => code.as_deref(),
            _ => None,
        }
    }
}
