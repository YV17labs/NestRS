use nest_rs_core::{Instance, async_trait};

use crate::{MailDelivery, MailError, MailReceipt, MailTransport};

/// The transport `memory:///` names: every mail is accepted, and none is kept.
pub(crate) struct MemoryTransport;

#[async_trait]
impl<I: Instance> MailTransport<I> for MemoryTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "memory"
    }
}
