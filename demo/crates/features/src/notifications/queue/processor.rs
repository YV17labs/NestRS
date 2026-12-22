use std::sync::Arc;

use anyhow::Result;
use nest_rs::core::injectable;
use nest_rs::queue::processor;

use crate::notifications::{NotificationsQueue, NotificationsService, NotifyCommand};

#[injectable]
pub struct NotificationsProcessor {
    #[inject]
    svc: Arc<NotificationsService>,
}

#[processor]
impl NotificationsProcessor {
    #[process(queue = NotificationsQueue, retries = 3)]
    async fn notify(&self, job: NotifyCommand) -> Result<()> {
        self.svc.persist(job).await?;
        Ok(())
    }
}
