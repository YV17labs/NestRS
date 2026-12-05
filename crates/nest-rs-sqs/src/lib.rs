//! Amazon SQS for nestrs — one client per instance, and the queue port's
//! binding over it.
//!
//! [`SqsModule`] opens the default instance's [`SqsClient`]
//! (`<PREFIX>_SQS__*`): the region, an endpoint in place of AWS's own (a
//! server speaking SQS's API, such as ElasticMQ or LocalStack), static
//! credentials or the AWS default chain, the call budgets, and what the
//! endpoint's certificate must chain to. Every call goes through an HTTPS
//! client on aws-lc-rs.
//!
//! - **queue** — `SqsQueueModule` binds the queue port over it: the port's
//!   `Jobs` a feature injects to `.push(AudioQueue, job).await?`, and the
//!   consumer the port's `QueueWorker` runs every `#[process]` method through
//!   in an app reaching one, whose host brings `QueueModule`. A job is one
//!   message on the standard queue named as the port's queue, leased by its
//!   visibility timeout, and dead-lettered to `<queue>-dlq`. Both queues are
//!   the deployment's to create, unless `SqsQueueConfig::create_queues` lets a
//!   worker's boot create those it consumes.
//!
//! An app opening a second SQS client names it with an instance marker:
//! `SqsModule<Billing>` reads `<PREFIX>_SQS__BILLING__*`.

#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

/// This crate's span target.
pub const TARGET: &str = "nest_rs::sqs";

mod client;
mod config;
mod error;
mod module;
#[cfg(feature = "queue")]
mod queue;

pub use client::SqsClient;
pub use config::SqsConfig;
pub use error::SqsError;
pub use module::{SqsModule, SqsSetup};
#[cfg(feature = "queue")]
pub use queue::{SqsQueueConfig, SqsQueueModule, SqsQueueProducer, SqsQueueSetup};

/// Called by this crate's own suites. Not API: may change in any release.
#[cfg(feature = "__kit")]
#[doc(hidden)]
pub mod __private {
    pub use crate::queue::kit::{forget, held};
}
