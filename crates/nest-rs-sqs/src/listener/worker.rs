//! [`SqsListenerWorker`] — the transport [`SqsListenerModule`] attaches: one
//! listener's queue long-polled, each message handled on a task of its own
//! holding one of the listener's permits, its lease renewed while it runs.
//!
//! [`SqsListenerModule`]: super::SqsListenerModule

use std::borrow::Borrow;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use aws_sdk_sqs::types::{Message, MessageSystemAttributeName};
use nest_rs_config::{ConfigModule, Namespaced, instance_namespace};
use nest_rs_core::__private::RequestScopes;
use nest_rs_core::{
    Backoff, Container, Instance, Retries, SHUTDOWN_SETTLE_TIMEOUT, Transport, error_message,
    process_seed,
};
use nest_rs_database::UnitOfWork;
use nest_rs_queue::__private::foreign::{self, ForeignDelivery, Handled};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use super::{ForeignMessage, SqsListener, SqsListenerConfig};
use crate::receipt::stale;
use crate::{SqsClient, SqsConfig, SqsError, TARGET};

/// The `messaging.system` a listened message's span names, the queue
/// binding's.
const SYSTEM: &str = "sqs";

/// The most messages one `ReceiveMessage` hands over.
const RECEIVE_MOST: usize = 10;

/// The longest `WaitTimeSeconds` SQS takes.
const LONGEST_POLL: Duration = Duration::from_secs(20);

/// How far into its lease a message's renewal is sent: a third, as the queue
/// port's, so two renewals can fail before the lease lapses.
const RENEWAL_POINT: u32 = 3;

/// The wait before a failed receive is sent again: 250 ms, doubling up to
/// 5 s, the queue port's.
const CALL_RETRY: Backoff = Backoff::new(Duration::from_millis(250), Duration::from_secs(5));

/// The least a drain keeps back from its window to make cut messages visible
/// again, when the client answers faster.
const HAND_BACK_RESERVE: Duration = Duration::from_secs(5);

/// The transport running the listener `L` over the client of the instance
/// `I`, which [`SqsListenerModule`](super::SqsListenerModule) attaches: an app
/// never builds one, a test harness spawns one.
pub struct SqsListenerWorker<L, I = nest_rs_core::Unnamed> {
    ready: Option<Ready<L, I>>,
    shutdown_timeout: Duration,
    instance: PhantomData<fn() -> I>,
}

impl<L, I> Default for SqsListenerWorker<L, I> {
    fn default() -> Self {
        Self::new()
    }
}

/// What a configured worker serves.
struct Ready<L, I> {
    listener: Arc<L>,
    client: SqsClient<I>,
    url: String,
    config: SqsListenerConfig,
    scopes: RequestScopes,
    unit_of_work: Option<Arc<dyn UnitOfWork>>,
}

impl<L, I> SqsListenerWorker<L, I> {
    /// A worker with nothing to run yet: the listener, the client and the
    /// settings are read from the container at boot.
    pub fn new() -> Self {
        Self {
            ready: None,
            shutdown_timeout: SqsListenerConfig::default().shutdown_timeout,
            instance: PhantomData,
        }
    }
}

#[async_trait]
impl<L: SqsListener, I: Instance> Transport for SqsListenerWorker<L, I> {
    fn name() -> String {
        format!("sqs-listener {}", L::QUEUE)
    }

    async fn configure(&mut self, container: &Container) -> anyhow::Result<()> {
        let listener_name = nest_rs_core::__private::short_type_name::<L>();
        let held = ConfigModule::resolved_for::<I, SqsListenerConfig>(container)?;
        let instance: &SqsListenerConfig = (*held).borrow();
        let config = instance.for_listener::<L>()?;
        let listener = container.get::<L>().ok_or_else(|| {
            anyhow::anyhow!(
                "`SqsListenerModule<{listener_name}>` attaches a listener no module provides: \
                 list `{listener_name}` in the `providers` of the module importing it"
            )
        })?;
        let client = SqsClient::<I>::of(container, "SqsListenerModule")?;
        let lease_var = match L::LEASE {
            Some(_) => format!("`{listener_name}::LEASE`"),
            None => {
                SqsListenerConfig::LEASE.var(&instance_namespace::<I>(SqsListenerConfig::NAMESPACE))
            }
        };
        renewable::<I>(config.lease, client.budget(), lease_var)?;
        let url = match client.queue_url(L::QUEUE).await {
            Ok(url) => url,
            Err(SqsError::NoQueue { queue }) => {
                return Err(SqsError::NoListenedQueue {
                    queue,
                    listener: listener_name,
                }
                .into());
            }
            Err(error) => return Err(error.into()),
        };
        self.shutdown_timeout = config.shutdown_timeout;
        self.ready = Some(Ready {
            listener,
            client,
            url,
            config,
            scopes: RequestScopes::new(container.clone()),
            unit_of_work: container.get_dyn::<dyn UnitOfWork>(),
        });
        Ok(())
    }

    async fn serve(self: Box<Self>, cancel: CancellationToken) -> anyhow::Result<()> {
        let Some(ready) = self.ready else {
            cancel.cancelled().await;
            return Ok(());
        };
        Arc::new(Run::new(ready)).serve(cancel).await;
        Ok(())
    }

    /// The drain window lets messages in hand finish; the settle is for the
    /// client letting go of what it opened.
    fn stop_bound(&self) -> Duration {
        self.shutdown_timeout + SHUTDOWN_SETTLE_TIMEOUT
    }
}

/// Refuse a lease whose renewal, sent a third into it, could land after it
/// lapsed though it waits out the whole call budget.
fn renewable<I: Instance>(
    lease: Duration,
    budget: Duration,
    lease_var: String,
) -> Result<(), SqsError> {
    if nest_rs_queue::lease_fits_renewal(lease, budget) {
        return Ok(());
    }
    Err(SqsError::BudgetPastLease {
        budget,
        lease,
        lease_var,
        budget_var: SqsConfig::OPERATION_TIMEOUT
            .var(&instance_namespace::<I>(SqsConfig::NAMESPACE)),
    })
}

/// One listener's loop.
struct Run<L, I> {
    ready: Ready<L, I>,
    host: String,
    permits: Arc<Semaphore>,
    /// Fired when the drain's patience ran out: running handlers are cut and
    /// their messages made visible again.
    interrupt: CancellationToken,
    tasks: TaskTracker,
}

/// How one message's handling ended, from where its lease stands.
enum Ended {
    Handled(Handled),
    Lost,
    Cut,
}

impl<L: SqsListener, I: Instance> Run<L, I> {
    fn new(ready: Ready<L, I>) -> Self {
        Self {
            permits: Arc::new(Semaphore::new(
                ready.config.concurrency.min(Semaphore::MAX_PERMITS),
            )),
            host: nest_rs_core::__private::short_type_name::<L>(),
            ready,
            interrupt: CancellationToken::new(),
            tasks: TaskTracker::new(),
        }
    }

    /// Receive until `stop`, then drain within the window.
    async fn serve(self: Arc<Self>, stop: CancellationToken) {
        let window = self.ready.config.shutdown_timeout;
        let reserve = HAND_BACK_RESERVE
            .max(self.ready.client.budget())
            .min(window / 2);
        Arc::clone(&self).receive(&stop).await;
        self.tasks.close();
        if tokio::time::timeout(window.saturating_sub(reserve), self.tasks.wait())
            .await
            .is_err()
        {
            tracing::warn!(
                target: TARGET,
                queue = L::QUEUE,
                running = self.tasks.len(),
                "SQS messages still handled as the shutdown window closes; cutting them to make \
                 their messages visible again",
            );
            self.interrupt.cancel();
            if tokio::time::timeout(reserve, self.tasks.wait())
                .await
                .is_err()
            {
                tracing::error!(
                    target: TARGET,
                    queue = L::QUEUE,
                    cut = self.tasks.len(),
                    "SQS listener did not stop within the shutdown window; a message cut here \
                     is delivered again once its lease lapses",
                );
            }
        }
    }

    /// Ask for as many messages as permits are free, until `stop`. A receive
    /// in flight at the stop is answered, and what it brought made visible
    /// again at once.
    async fn receive(self: Arc<Self>, stop: &CancellationToken) {
        let mut retries = Retries::new(
            CALL_RETRY,
            process_seed() ^ Backoff::seed(L::QUEUE.as_bytes()),
        );
        let client = &self.ready.client;
        let poll = LONGEST_POLL.min(client.budget() / 2);
        let lease = visibility(self.ready.config.lease);
        loop {
            let first = tokio::select! {
                biased;
                () = stop.cancelled() => return,
                permit = Arc::clone(&self.permits).acquire_owned() => match permit {
                    Ok(permit) => permit,
                    Err(_) => return,
                },
            };
            let mut permits = vec![first];
            while permits.len() < RECEIVE_MOST
                && let Ok(more) = Arc::clone(&self.permits).try_acquire_owned()
            {
                permits.push(more);
            }
            let received = client
                .sdk()
                .receive_message()
                .queue_url(&self.ready.url)
                .max_number_of_messages(i32::try_from(permits.len()).unwrap_or(1))
                .wait_time_seconds(i32::try_from(poll.as_secs()).unwrap_or(0))
                .visibility_timeout(lease)
                .message_system_attribute_names(MessageSystemAttributeName::ApproximateReceiveCount)
                .message_attribute_names("All")
                .send()
                .await;
            let messages = match received {
                Ok(received) => {
                    retries.reset();
                    received.messages.unwrap_or_default()
                }
                Err(error) => {
                    drop(permits);
                    let error = SqsError::call("ReceiveMessage", &error);
                    let wait = retries.next_wait();
                    tracing::warn!(
                        target: TARGET,
                        queue = L::QUEUE,
                        error = %error_message(&error),
                        retry_in_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                        "SQS listener's receive failed; retrying",
                    );
                    tokio::select! {
                        () = stop.cancelled() => return,
                        () = tokio::time::sleep(wait) => {}
                    }
                    continue;
                }
            };
            let stopped = stop.is_cancelled();
            for message in messages {
                let Some(handle) = message.receipt_handle.clone() else {
                    continue;
                };
                match permits.pop() {
                    Some(permit) if !stopped => {
                        let run = Arc::clone(&self);
                        self.tasks
                            .spawn(async move { run.deliver(message, handle, permit).await });
                    }
                    _ => {
                        let run = Arc::clone(&self);
                        self.tasks
                            .spawn(async move { run.hand_back(&handle).await });
                    }
                }
            }
            if stopped {
                return;
            }
        }
    }

    /// Handle one message to its end: deleted once handled, left to its lease
    /// once failed, made visible again once cut by the drain.
    async fn deliver(
        self: Arc<Self>,
        message: Message,
        handle: String,
        _permit: OwnedSemaphorePermit,
    ) {
        let message = ForeignMessage::received(message);
        let message_id = message.message_id().to_owned();
        let receive_count = message.receive_count();
        let delivery = ForeignDelivery {
            system: SYSTEM,
            queue: L::QUEUE,
            message_id: &message_id,
            receive_count,
            host: &self.host,
        };
        let handling = foreign::handle(
            delivery,
            self.ready.scopes.open(),
            self.ready.unit_of_work.as_ref(),
            self.ready.config.timeout,
            self.ready.listener.handle(message),
        );
        let ended = tokio::select! {
            biased;
            () = self.interrupt.cancelled() => Ended::Cut,
            () = self.renew(&handle) => Ended::Lost,
            handled = handling => Ended::Handled(handled),
        };
        match ended {
            Ended::Handled(Handled::Done) => self.delete(&handle, &message_id).await,
            // Left invisible until its lease lapses: SQS then delivers it
            // again, and its redrive policy moves it past `maxReceiveCount`.
            Ended::Handled(_) => {}
            Ended::Lost => tracing::warn!(
                target: TARGET,
                queue = L::QUEUE,
                message_id = %message_id,
                "SQS message's lease was lost while it was handled; its handler was cut, its \
                 writes rolled back, and the delivery now holding it decides",
            ),
            Ended::Cut => {
                tracing::info!(
                    target: TARGET,
                    queue = L::QUEUE,
                    message_id = %message_id,
                    reason = "shutdown",
                    "SQS message handed back to the queue",
                );
                self.hand_back(&handle).await;
            }
        }
    }

    /// Renew the lease on `handle` every third of it; return once it is lost
    /// — SQS refused the handle, or no renewal was confirmed for a whole
    /// lease. Never returns while the lease holds.
    async fn renew(&self, handle: &str) {
        let lease = self.ready.config.lease;
        let mut confirmed = tokio::time::Instant::now();
        loop {
            tokio::time::sleep(lease / RENEWAL_POINT).await;
            let renewed = self
                .ready
                .client
                .sdk()
                .change_message_visibility()
                .queue_url(&self.ready.url)
                .receipt_handle(handle)
                .visibility_timeout(visibility(lease))
                .send()
                .await;
            match renewed {
                Ok(_) => confirmed = tokio::time::Instant::now(),
                Err(error) => {
                    let error = SqsError::call("ChangeMessageVisibility", &error);
                    if stale(error.code()) {
                        return;
                    }
                    tracing::warn!(
                        target: TARGET,
                        queue = L::QUEUE,
                        error = %error_message(&error),
                        "SQS message's lease not renewed; retrying at the next third",
                    );
                    if confirmed.elapsed() >= lease {
                        return;
                    }
                }
            }
        }
    }

    /// Delete a handled message. A handle SQS no longer holds means its lease
    /// lapsed first: the message is delivered again, which at-least-once
    /// allows and the handler's idempotency covers.
    async fn delete(&self, handle: &str, message_id: &str) {
        let deleted = self
            .ready
            .client
            .sdk()
            .delete_message()
            .queue_url(&self.ready.url)
            .receipt_handle(handle)
            .send()
            .await;
        if let Err(error) = deleted {
            let error = SqsError::call("DeleteMessage", &error);
            tracing::error!(
                target: TARGET,
                queue = L::QUEUE,
                message_id,
                error = %error_message(&error),
                "SQS message handled but not deleted; it is delivered again once its lease lapses",
            );
        }
    }

    /// Make the message on `handle` visible again at once, for another
    /// replica: what the drain does with what it does not run.
    async fn hand_back(&self, handle: &str) {
        let changed = self
            .ready
            .client
            .sdk()
            .change_message_visibility()
            .queue_url(&self.ready.url)
            .receipt_handle(handle)
            .visibility_timeout(0)
            .send()
            .await;
        if let Err(error) = changed {
            let error = SqsError::call("ChangeMessageVisibility", &error);
            if !stale(error.code()) {
                tracing::warn!(
                    target: TARGET,
                    queue = L::QUEUE,
                    error = %error_message(&error),
                    "SQS message not handed back; it is delivered again once its lease lapses",
                );
            }
        }
    }
}

/// `lease` in whole seconds, as a visibility timeout.
fn visibility(lease: Duration) -> i32 {
    i32::try_from(lease.as_secs()).unwrap_or(i32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nest_rs_core::Unnamed;

    #[test]
    fn the_defaults_fit_and_a_lease_no_renewal_fits_is_refused() {
        let budget = SqsConfig::default().operation_timeout;
        let var = || nest_rs_config::var_name("sqs__listener", "LEASE_SECS");
        assert!(renewable::<Unnamed>(SqsListenerConfig::default().lease, budget, var()).is_ok());
        let Err(refused) = renewable::<Unnamed>(Duration::from_secs(10), budget, var()) else {
            panic!("a lease no renewal fits must be refused");
        };
        let rendered = refused.to_string();
        assert!(
            rendered.contains(&nest_rs_config::var_name("sqs__listener", "LEASE_SECS")),
            "{rendered}"
        );
    }
}
