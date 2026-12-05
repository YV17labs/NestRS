//! The queue port's binding over SQS: [`SqsQueueModule`] provides the port's
//! `Jobs` over [`SqsQueueProducer`] and the consumer its worker runs.
//!
//! **One job, one message.** A job is filed as one message on the standard
//! queue named as the port's queue, its body the sealed envelope as the port
//! handed it. Its lease is the message's visibility timeout
//! ([`SqsQueueConfig::lease`]), renewed by `ChangeMessageVisibility`; its
//! delivery count is SQS's `ApproximateReceiveCount`. Every end is fenced on
//! the lease first — a `ChangeMessageVisibility` that SQS refuses for a
//! receipt handle no longer current answers the lease lost — and then written:
//! a completion deletes the message; a retry, a deferral and a requeue send
//! the record the port hands back, then delete the message; a dead letter
//! sends the record to `<queue>-dlq`, its reason as an attribute, then deletes
//! it. A job is delayed by `DelaySeconds`, and one due past SQS's fifteen
//! minutes carries its instant and is filed again until it is due.

mod backend;
mod config;
mod consumer;
#[cfg(feature = "__kit")]
pub(crate) mod kit;
mod message;
mod module;
mod producer;

pub use config::SqsQueueConfig;
pub use module::{SqsQueueModule, SqsQueueSetup};
pub use producer::SqsQueueProducer;
