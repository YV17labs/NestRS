//! A listener for **foreign messages**: messages on an SQS queue that no push
//! through the queue port sealed, whose body is the sender's own text — an
//! Amazon S3 event notification, another system's command.
//!
//! An app implements [`SqsListener`] on an `#[injectable]` provider, lists it
//! in a module's `providers`, and imports [`SqsListenerModule<L>`] beside it:
//! the module attaches a transport long-polling the listener's queue.
//!
//! **One message, one unit of work.** Each message runs the handler in a
//! transaction of its own, committed when it answers `Ok`; then the message is
//! deleted. A handler failing, panicking or running past its timeout rolls its
//! writes back and leaves the message on the queue, delivered again once its
//! visibility timeout lapses — so a handler is idempotent, as every queue
//! handler is: delivery is at least once.
//!
//! **The queue's redrive policy bounds the retries.** Unlike the queue port,
//! which counts a job's attempts and dead-letters it with its reason, a
//! listener counts nothing: a message that keeps failing is delivered again
//! until SQS moves it to the dead-letter queue its redrive policy names
//! (`maxReceiveCount`). A queue without one redelivers a failing message until
//! its retention period ends.
//!
//! **Every listener of an instance shares its [`SqsListenerConfig`]**, and a
//! listener overrides its concurrency, lease or timeout with the matching
//! constant of [`SqsListener`].
//!
//! **The lease is the visibility timeout** ([`SqsListenerConfig::lease`]),
//! renewed every third of it while the handler runs; a renewal SQS refuses —
//! the message was received again — cuts the handler, its writes rolled back.
//! On shutdown the listener stops receiving, lets running handlers finish
//! within [`SqsListenerConfig::shutdown_timeout`], then cuts the rest and
//! makes their messages visible again at once.

mod config;
mod message;
mod module;
mod s3;
mod worker;

use std::future::Future;
use std::time::Duration;

pub use config::SqsListenerConfig;
pub use message::{ForeignMessage, ForeignMessageError};
pub use module::{SqsListenerModule, SqsListenersModule, SqsListenersSetup};
pub use s3::{S3EventNotification, S3EventRecord};
pub use worker::SqsListenerWorker;

/// A handler for the foreign messages of one SQS queue, implemented on an
/// `#[injectable]` provider and attached by [`SqsListenerModule`].
///
/// ```no_run
/// use nest_rs_core::injectable;
/// use nest_rs_sqs::{ForeignMessage, S3EventNotification, SqsListener};
///
/// #[injectable]
/// #[derive(Default)]
/// pub struct UploadsListener;
///
/// impl SqsListener for UploadsListener {
///     const QUEUE: &'static str = "uploads";
///
///     async fn handle(&self, message: ForeignMessage) -> anyhow::Result<()> {
///         if let S3EventNotification::Records(records) = S3EventNotification::parse(&message)? {
///             for record in records {
///                 tracing::debug!(bucket = %record.bucket, "object created");
///             }
///         }
///         Ok(())
///     }
/// }
/// ```
pub trait SqsListener: Send + Sync + 'static {
    /// The name of the queue this listener reads, as SQS names it.
    const QUEUE: &'static str;

    /// How many of this listener's messages one replica handles at once, in
    /// place of the instance's [`SqsListenerConfig::concurrency`]; `None`
    /// keeps it. Held to the same range, a refusal failing the boot.
    const CONCURRENCY: Option<usize> = None;

    /// The visibility timeout this listener's messages are received under and
    /// renewed to, in place of the instance's [`SqsListenerConfig::lease`]; `None`
    /// keeps it. Whole seconds, held to the same range.
    const LEASE: Option<Duration> = None;

    /// How long this listener's handler runs before it is cut, in place of the
    /// instance's [`SqsListenerConfig::timeout`]; `None` keeps it. Held to the
    /// same range.
    const TIMEOUT: Option<Duration> = None;

    /// Handle one message, in a unit of work of its own: `Ok` commits it and
    /// deletes the message, `Err` rolls it back and leaves the message to be
    /// delivered again. The error is logged once, with its chain.
    fn handle(&self, message: ForeignMessage) -> impl Future<Output = anyhow::Result<()>> + Send;
}
