//! The queue port's consumer half over SQS: each delivery is one received
//! message, leased by its visibility timeout and ended fenced on its receipt
//! handle.
//!
//! **The fence.** Every end first sets the message's visibility to the lease
//! through the delivery's receipt handle. SQS refuses a handle that is no
//! longer current — the message was received again after its lease lapsed,
//! or is gone — and the end answers the lease lost, writing nothing. Past the
//! fence, the end holds the message a whole lease: its writes land before
//! another worker can receive it, unless a call outlives the lease, which the
//! boot refuses (`lease_fits_renewal`).

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use aws_sdk_sqs::types::{
    ChangeMessageVisibilityBatchRequestEntry, Message, MessageSystemAttributeName,
    QueueAttributeName,
};
use nest_rs_core::Instance;
use nest_rs_queue::{
    Ask, Delivery, Disposition, JobConsumer, LeaseHold, Prepared, ProcessMethod, QueueBackend,
    QueueError, Received,
};

use super::backend::BACKEND;
use super::message::{self, DEFERRED_AT, DUE_AT, DUE_SLACK, Outgoing};
use crate::{SqsClient, SqsError};

/// The most messages one `ReceiveMessage` hands over.
const RECEIVE_MOST: u32 = 10;

/// The longest `WaitTimeSeconds` SQS takes.
const LONGEST_POLL: Duration = Duration::from_secs(20);

/// The most entries one `ChangeMessageVisibilityBatch` takes.
const RENEW_MOST: usize = 10;

/// How long a dead-letter queue the binding creates keeps a message, in
/// seconds: the fourteen days SQS allows at most, since a dead letter waits
/// for a person, where SQS's four-day default would drop it unread.
const DEAD_LETTER_RETENTION_SECS: &str = "1209600";

/// The lease of one delivery: the receipt handle it was received under.
pub(crate) struct Lease {
    handle: String,
    /// When the job was first filed back unread for a newer release.
    deferred_at: Option<u64>,
}

/// The queues one method reads and dead-letters to.
struct Urls {
    /// The queue's name, as the port's.
    name: &'static str,
    queue: String,
    dead: String,
}

/// The consumer [`SqsQueueModule`](crate::SqsQueueModule) binds as the
/// port's `BoundConsumer`.
pub(crate) struct SqsQueueConsumer<I> {
    client: SqsClient<I>,
    lease: Duration,
    /// Whether `prepare` creates a queue SQS holds none of.
    create_queues: bool,
    urls: OnceLock<HashMap<&'static str, Urls>>,
}

/// `prepare` ran twice: a defect of the worker.
#[derive(Debug, thiserror::Error)]
#[error("the SQS consumer was prepared twice")]
struct PreparedTwice;

/// A method `prepare` was not handed: a defect of the worker.
#[derive(Debug, thiserror::Error)]
#[error("the SQS consumer was not prepared for the method `{0}`")]
struct Unprepared(&'static str);

/// A disposition this binding does not know: a newer port than the binding.
#[derive(Debug, thiserror::Error)]
#[error("the SQS consumer does not know this disposition: upgrade nest-rs-sqs")]
struct UnknownDisposition;

/// A FIFO queue: a per-message delay, which the port's retries and delays are,
/// is refused on one.
#[derive(Debug, thiserror::Error)]
#[error(
    "the queue `{0}` names a FIFO queue, which refuses the per-message delay every retry \
     is: bind a standard queue"
)]
struct Fifo(&'static str);

impl<I: Instance> SqsQueueConsumer<I> {
    pub(crate) fn new(client: SqsClient<I>, lease: Duration, create_queues: bool) -> Self {
        Self {
            client,
            lease,
            create_queues,
            urls: OnceLock::new(),
        }
    }

    /// The URL of the queue named `name`, created with `attributes` when SQS
    /// holds none and the config opens creating it.
    async fn resolve(
        &self,
        name: &str,
        attributes: &[(QueueAttributeName, &str)],
    ) -> Result<String, QueueError> {
        match self.client.queue_url(name).await {
            Err(SqsError::NoQueue { .. }) if self.create_queues => self
                .client
                .create_queue(name, attributes)
                .await
                .map_err(QueueError::backend),
            resolved => resolved.map_err(QueueError::backend),
        }
    }

    fn urls(&self, method: &'static ProcessMethod) -> Result<&Urls, QueueError> {
        self.urls
            .get()
            .and_then(|urls| urls.get(method.name()))
            .ok_or_else(|| QueueError::backend(Unprepared(method.name())))
    }

    /// The lease in whole seconds, as a visibility timeout.
    fn visibility(&self) -> i32 {
        i32::try_from(self.lease.as_secs()).unwrap_or(i32::MAX)
    }

    /// Set the visibility of the message `lease` holds to `secs`: `Lost`
    /// when SQS refuses the handle as no longer current.
    async fn hold(&self, url: &str, lease: &Lease, secs: i32) -> Result<LeaseHold, QueueError> {
        let changed = self
            .client
            .sdk()
            .change_message_visibility()
            .queue_url(url)
            .receipt_handle(&lease.handle)
            .visibility_timeout(secs)
            .send()
            .await;
        match changed {
            Ok(_) => Ok(LeaseHold::Held),
            Err(error) => {
                let error = SqsError::call("ChangeMessageVisibility", &error);
                if message::stale(error.code()) {
                    Ok(LeaseHold::Lost)
                } else {
                    Err(QueueError::backend(error))
                }
            }
        }
    }

    /// Delete the message `lease` holds: `Lost` when SQS refuses the handle.
    async fn delete(&self, url: &str, lease: &Lease) -> Result<LeaseHold, QueueError> {
        let deleted = self
            .client
            .sdk()
            .delete_message()
            .queue_url(url)
            .receipt_handle(&lease.handle)
            .send()
            .await;
        match deleted {
            Ok(_) => Ok(LeaseHold::Held),
            Err(error) => {
                let error = SqsError::call("DeleteMessage", &error);
                if message::stale(error.code()) {
                    Ok(LeaseHold::Lost)
                } else {
                    Err(QueueError::backend(error))
                }
            }
        }
    }

    /// File `outgoing` on the queue at `url`, then delete the message
    /// `lease` holds.
    async fn refile(
        &self,
        url: &str,
        from: &str,
        lease: &Lease,
        outgoing: Outgoing,
    ) -> Result<LeaseHold, QueueError> {
        message::send(&self.client, url, vec![outgoing])
            .await
            .map_err(QueueError::backend)?;
        self.delete(from, lease).await
    }

    /// The delivery of `message`, or `None` when it is not due yet and was
    /// filed again for the time it still waits.
    async fn delivery(
        &self,
        urls: &Urls,
        message: Message,
        now: u64,
    ) -> Result<Option<Delivery<Lease>>, QueueError> {
        let number = |name: &str| {
            message
                .message_attributes()
                .and_then(|attributes| attributes.get(name))
                .and_then(|value| value.string_value())
                .and_then(|value| value.parse::<u64>().ok())
        };
        let due_at = number(DUE_AT);
        let deferred_at = number(DEFERRED_AT);
        let count = message
            .attributes()
            .and_then(|attributes| {
                attributes.get(&MessageSystemAttributeName::ApproximateReceiveCount)
            })
            .and_then(|count| count.parse::<u32>().ok())
            .unwrap_or(1);
        let Some(handle) = message.receipt_handle else {
            return Ok(None);
        };
        #[cfg(feature = "__kit")]
        super::kit::track(urls.name, &handle);
        let lease = Lease {
            handle,
            deferred_at,
        };
        let body = message.body.unwrap_or_default();
        let early = Duration::from_millis(due_at.unwrap_or(0).saturating_sub(now));
        if early > DUE_SLACK {
            // Held past the fifteen minutes a delay reaches: filed again for
            // what remains, its instant kept, and never handed over.
            tracing::debug!(
                target: crate::TARGET,
                queue = urls.name,
                early_ms = u64::try_from(early.as_millis()).unwrap_or(u64::MAX),
                "a job delayed past fifteen minutes is filed again for what remains",
            );
            self.refile(
                &urls.queue,
                &urls.queue,
                &lease,
                Outgoing {
                    body,
                    due_at,
                    deferred_at,
                    reason: None,
                },
            )
            .await?;
            return Ok(None);
        }
        let mut delivery = Delivery::new(body.into_bytes(), lease, self.lease)
            .with_delivery_count(count)
            .with_backend_id(message.message_id.unwrap_or_default());
        if let Some(first) = deferred_at {
            delivery = delivery.with_deferred_for(Duration::from_millis(now.saturating_sub(first)));
        }
        Ok(Some(delivery))
    }
}

impl<I: Instance> JobConsumer for SqsQueueConsumer<I> {
    type Lease = Lease;

    fn backend(&self) -> &'static QueueBackend {
        &BACKEND
    }

    async fn prepare(&self, methods: &[&'static ProcessMethod]) -> Result<Prepared, QueueError> {
        let mut urls = HashMap::with_capacity(methods.len());
        for method in methods {
            let name = method.queue();
            if name.ends_with(".fifo") {
                return Err(QueueError::backend(Fifo(name)));
            }
            let queue = self.resolve(name, &[]).await?;
            let dead = self
                .resolve(
                    &format!("{name}-dlq"),
                    &[(
                        QueueAttributeName::MessageRetentionPeriod,
                        DEAD_LETTER_RETENTION_SECS,
                    )],
                )
                .await?;
            urls.insert(method.name(), Urls { name, queue, dead });
        }
        if self.urls.set(urls).is_err() {
            return Err(QueueError::backend(PreparedTwice));
        }
        Ok(Prepared::new(self.client.budget()))
    }

    async fn receive(
        &self,
        method: &'static ProcessMethod,
        ask: Ask,
    ) -> Result<Received<Lease>, QueueError> {
        let urls = self.urls(method)?;
        // The poll stays inside the call's budget, whose answer it waits for.
        let poll = ask.wait.min(self.client.budget() / 2).min(LONGEST_POLL);
        let received = self
            .client
            .sdk()
            .receive_message()
            .queue_url(&urls.queue)
            .max_number_of_messages(i32::try_from(ask.max.get().min(RECEIVE_MOST)).unwrap_or(1))
            .wait_time_seconds(i32::try_from(poll.as_secs()).unwrap_or(0))
            .visibility_timeout(self.visibility())
            .message_system_attribute_names(MessageSystemAttributeName::ApproximateReceiveCount)
            .message_attribute_names("All")
            .send()
            .await
            .map_err(|error| QueueError::backend(SqsError::call("ReceiveMessage", &error)))?;
        let now = message::millis(SystemTime::now());
        let mut deliveries = Vec::new();
        for message in received.messages.unwrap_or_default() {
            if let Some(delivery) = self.delivery(urls, message, now).await? {
                deliveries.push(delivery);
            }
        }
        Ok(Received::new(deliveries))
    }

    async fn renew(
        &self,
        method: &'static ProcessMethod,
        leases: &[&Lease],
    ) -> Result<Vec<LeaseHold>, QueueError> {
        let urls = self.urls(method)?;
        let mut held = Vec::with_capacity(leases.len());
        for chunk in leases.chunks(RENEW_MOST) {
            let entries = chunk
                .iter()
                .enumerate()
                .map(|(at, lease)| {
                    ChangeMessageVisibilityBatchRequestEntry::builder()
                        .id(at.to_string())
                        .receipt_handle(&lease.handle)
                        .visibility_timeout(self.visibility())
                        .build()
                        .map_err(|error| {
                            QueueError::backend(SqsError::Call {
                                call: "ChangeMessageVisibilityBatch",
                                reason: error.to_string(),
                                code: None,
                            })
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let renewed = self
                .client
                .sdk()
                .change_message_visibility_batch()
                .queue_url(&urls.queue)
                .set_entries(Some(entries))
                .send()
                .await
                .map_err(|error| {
                    QueueError::backend(SqsError::call("ChangeMessageVisibilityBatch", &error))
                })?;
            let mut answers = vec![None; chunk.len()];
            for done in renewed.successful() {
                if let Some(answer) = done
                    .id()
                    .parse::<usize>()
                    .ok()
                    .and_then(|at| answers.get_mut(at))
                {
                    *answer = Some(LeaseHold::Held);
                }
            }
            for failed in renewed.failed() {
                let hold = if message::stale(Some(failed.code())) {
                    LeaseHold::Lost
                } else {
                    return Err(QueueError::backend(SqsError::Call {
                        call: "ChangeMessageVisibilityBatch",
                        reason: format!(
                            "{}{}",
                            failed.code(),
                            failed
                                .message()
                                .map(|message| format!(": {message}"))
                                .unwrap_or_default()
                        ),
                        code: Some(failed.code().to_owned()),
                    }));
                };
                if let Some(answer) = failed
                    .id()
                    .parse::<usize>()
                    .ok()
                    .and_then(|at| answers.get_mut(at))
                {
                    *answer = Some(hold);
                }
            }
            // A lease SQS answered nothing for is not known held.
            held.extend(
                answers
                    .into_iter()
                    .map(|answer| answer.unwrap_or(LeaseHold::Lost)),
            );
        }
        Ok(held)
    }

    async fn settle(
        &self,
        method: &'static ProcessMethod,
        lease: &Lease,
        disposition: Disposition<'_>,
    ) -> Result<LeaseHold, QueueError> {
        let urls = self.urls(method)?;
        if matches!(
            self.hold(&urls.queue, lease, self.visibility()).await?,
            LeaseHold::Lost
        ) {
            return Ok(LeaseHold::Lost);
        }
        let now = message::millis(SystemTime::now());
        let after = |after: Duration| {
            (!after.is_zero())
                .then(|| now.saturating_add(u64::try_from(after.as_millis()).unwrap_or(u64::MAX)))
        };
        let record = |record: &[u8]| Outgoing::of(record).map_err(QueueError::backend);
        match disposition {
            Disposition::Complete => self.delete(&urls.queue, lease).await,
            Disposition::Retry {
                after: wait,
                record: bytes,
                ..
            } => {
                let outgoing = Outgoing {
                    due_at: after(wait),
                    ..record(bytes)?
                };
                self.refile(&urls.queue, &urls.queue, lease, outgoing).await
            }
            Disposition::Defer {
                after: wait,
                record: bytes,
                ..
            } => {
                let outgoing = Outgoing {
                    due_at: after(wait),
                    deferred_at: Some(lease.deferred_at.unwrap_or(now)),
                    ..record(bytes)?
                };
                self.refile(&urls.queue, &urls.queue, lease, outgoing).await
            }
            Disposition::Requeue { record: bytes, .. } => {
                self.refile(&urls.queue, &urls.queue, lease, record(bytes)?)
                    .await
            }
            Disposition::DeadLetter {
                reason,
                record: bytes,
                ..
            } => {
                let outgoing = Outgoing {
                    reason: Some(reason.to_owned()),
                    ..record(bytes)?
                };
                self.refile(&urls.dead, &urls.queue, lease, outgoing).await
            }
            _ => Err(QueueError::backend(UnknownDisposition)),
        }
    }
}
