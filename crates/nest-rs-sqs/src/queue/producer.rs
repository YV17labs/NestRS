//! [`SqsQueueProducer`] — the queue port's producer half over the shared
//! [`SqsClient`]: the [`JobProducer`] the port's `Jobs` hands each push to.
//!
//! A push sends each sealed envelope as one message, in batches of ten: a
//! push is not atomic across batches, and an envelope sent again — a
//! `SendMessageBatch` the SDK retried, a record the outbox relay sent twice —
//! is filed again, since a standard queue keeps no id to skip it by. Why a
//! FIFO queue's deduplication would not close that, and what a push inside a
//! transaction gets instead, is the SQS page's *What a standard queue cannot
//! keep* (nestrs.dev/queue/sqs).

use std::borrow::Cow;
use std::time::SystemTime;

use async_trait::async_trait;
use nest_rs_core::__private::{instance_phrase, typed_import};
use nest_rs_core::{Instance, Unnamed};
use nest_rs_queue::{Envelope, JobProducer, PushOptions, QueueBackend, QueueError, QueueName};

use super::backend::BACKEND;
use super::message::{self, Outgoing};
use crate::SqsClient;

/// The producer a feature's pushes reach. Bound by
/// [`SqsQueueModule`](crate::SqsQueueModule) under its own name and as the
/// port's `Jobs`; a `Clone` shares the underlying client. `I` is the instance
/// it pushes through.
pub struct SqsQueueProducer<I = Unnamed> {
    client: SqsClient<I>,
}

impl<I> Clone for SqsQueueProducer<I> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
        }
    }
}

impl<I: Instance> SqsQueueProducer<I> {
    /// A producer over the app's shared client.
    pub fn new(client: SqsClient<I>) -> Self {
        Self { client }
    }
}

impl<I: Instance> nest_rs_core::CarriesRemedy for SqsQueueProducer<I> {
    fn remedy() -> Cow<'static, str> {
        format!(
            "Bind the queue port on {} — `{}`, in place of any other queue binding — or push \
             jobs through the port's `Arc<nest_rs::queue::Jobs>`.",
            instance_phrase::<I>(),
            typed_import::<I>("nest_rs::sqs::SqsQueueModule"),
        )
        .into()
    }
}

#[async_trait]
impl<I: Instance> JobProducer for SqsQueueProducer<I> {
    fn backend(&self) -> &'static QueueBackend {
        &BACKEND
    }

    async fn enqueue(
        &self,
        queue: &QueueName,
        envelopes: Vec<Envelope>,
        options: &PushOptions,
    ) -> Result<(), QueueError> {
        let now = SystemTime::now();
        // An instant already past is an immediate push.
        let due_at = match options.delay() {
            None => None,
            Some(delay) => Some(delay.deadline(now)?)
                .filter(|due| *due > now)
                .map(message::millis),
        };
        let url = self
            .client
            .queue_url(queue.as_str())
            .await
            .map_err(QueueError::backend)?;
        let messages = envelopes
            .into_iter()
            .map(|envelope| {
                Ok(Outgoing {
                    body: serde_json::to_string(&envelope.into_json())?,
                    due_at,
                    ..Outgoing::default()
                })
            })
            .collect::<Result<Vec<_>, QueueError>>()?;
        message::send(&self.client, &url, messages)
            .await
            .map_err(QueueError::backend)
    }
}
