use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::injectable;
use nest_rs_queue::{Attempt, JobError, processor};

use crate::{MailMessage, MailQueue, Mailer};

/// The time RFC 5321 (4.5.3.2.6) gives a server to answer a message it was handed:
/// one cut sooner may have been accepted, and would be sent again.
const QUEUED_SEND: Duration = Duration::from_mins(10);

/// The mail queue's consumer.
#[injectable]
pub(crate) struct MailProcessor {
    #[inject]
    mailer: Arc<Mailer>,
}

#[processor]
impl MailProcessor {
    #[process(
        queue = MailQueue,
        retries = 20,
        concurrency = 5,
        transactional = false,
        timeout = "11m"
    )]
    async fn deliver(&self, mail: MailMessage, attempt: Attempt) -> Result<(), JobError> {
        self.mailer
            .deliver(attempt.job_id(), mail.into(), QUEUED_SEND)
            .await?;
        Ok(())
    }
}
