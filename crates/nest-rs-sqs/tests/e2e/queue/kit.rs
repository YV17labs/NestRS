//! The kit every queue backend runs, against SQS: each case on a queue of its
//! own, created with its dead-letter queue and purged before the case.

use std::time::Duration;

use nest_rs_core::module;
use nest_rs_queue::QueueName;
use nest_rs_sqs::{SqsModule, SqsQueueConfig, SqsQueueModule};
use nest_rs_testing::HeadlessApp;
use nest_rs_testing::queue::{KitBackend, KitLease};

/// The lease of the cases whose subject is a renewal.
const BRIEF: Duration = Duration::from_secs(4);

/// The call budget under the brief lease: a renewal a third into it lands.
const BRIEF_BUDGET: Duration = Duration::from_secs(1);

#[module(imports = [SqsModule::for_root(crate::sqs_config(nest_rs_sqs::SqsConfig::default().operation_timeout)), SqsQueueModule])]
struct KitModule;

/// The kit's backend: the suite's SQS, each case on a queue of its own.
struct SqsKit;

impl SqsKit {
    async fn url(queue: &str) -> anyhow::Result<String> {
        let created = crate::sdk().create_queue().queue_name(queue).send().await?;
        created
            .queue_url
            .ok_or_else(|| anyhow::anyhow!("no queue URL for {queue}"))
    }

    /// Set every lease received on `queue` to lapse at once.
    async fn lapse_all(queue: &QueueName) -> anyhow::Result<String> {
        let url = Self::url(queue.as_str()).await?;
        for handle in nest_rs_sqs::__private::held(queue.as_str()) {
            // A handle already ended is refused, as it should be.
            let _ = crate::sdk()
                .change_message_visibility()
                .queue_url(&url)
                .receipt_handle(handle)
                .visibility_timeout(0)
                .send()
                .await;
        }
        Ok(url)
    }
}

impl KitBackend for SqsKit {
    fn app(&self, lease: KitLease) -> nest_rs_testing::TestAppBuilder {
        let builder = HeadlessApp::builder().provide(SqsQueueConfig::with_lease(self.lease(lease)));
        match lease {
            KitLease::Brief => builder.provide(crate::sqs_config(BRIEF_BUDGET)),
            KitLease::Lasting => builder,
        }
        .module::<KitModule>()
    }

    fn lease(&self, lease: KitLease) -> Duration {
        match lease {
            KitLease::Brief => BRIEF,
            KitLease::Lasting => SqsQueueConfig::default().lease,
        }
    }

    async fn purge(&self, queue: &QueueName) -> anyhow::Result<()> {
        // Deleted and created afresh: a purge is refused more than once a
        // minute, and the kit purges between cases.
        for name in [queue.as_str().to_owned(), format!("{queue}-dlq")] {
            let url = Self::url(&name).await?;
            crate::sdk().delete_queue().queue_url(url).send().await?;
            Self::url(&name).await?;
        }
        nest_rs_sqs::__private::forget(queue.as_str());
        Ok(())
    }

    async fn lapse(&self, queue: &QueueName) -> anyhow::Result<()> {
        Self::lapse_all(queue).await.map(drop)
    }

    async fn take(&self, queue: &QueueName) -> anyhow::Result<()> {
        // Another holder receives every message, which SQS counts as a
        // delivery and gives a new receipt handle, and lets it lapse at once.
        let url = Self::lapse_all(queue).await?;
        crate::sdk()
            .receive_message()
            .queue_url(url)
            .max_number_of_messages(10)
            .visibility_timeout(0)
            .send()
            .await?;
        Ok(())
    }
}

/// The kit, against SQS — every case but one the binding cannot keep:
/// `an_envelope_enqueued_again_while_its_job_is_held_is_filed_once`. A
/// standard queue keeps no id an envelope sent again could be skipped by, so
/// it is filed again, which at-least-once delivery allows. A FIFO queue's
/// deduplication would not pass it either: it drops a duplicate for five
/// minutes from the first send, the case's resend after the job ended
/// included, and holds nothing past them. The SQS page says both.
mod cases {
    use super::SqsKit;

    nest_rs_testing::queue_kit!(@cases SqsKit;
        a_pushed_job_runs_once,
        a_method_runs_no_more_attempts_at_once_than_its_concurrency,
        a_retryable_failure_runs_again_as_the_next_attempt,
        a_spent_budget_dead_letters_the_job,
        a_job_whose_worker_died_mid_attempt_runs_on_another,
        a_lease_lost_under_a_live_worker_cuts_its_attempt_and_the_holder_decides,
        a_job_taking_its_worker_down_past_the_stall_limit_is_dead_lettered_unrun,
        the_drain_finishes_what_fits_its_window_and_hands_back_the_rest,
        a_long_attempt_keeps_its_lease_and_runs_once,
        a_delayed_push_runs_once_its_delay_has_passed,
        a_job_runs_in_the_trace_that_pushed_it,
    );
}
