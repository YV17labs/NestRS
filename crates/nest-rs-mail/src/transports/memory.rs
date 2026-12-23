use nest_rs_core::async_trait;

use crate::{MailDelivery, MailError, MailTransport};

/// The transport `memory:///` names: every mail is accepted, and none is kept.
pub(crate) struct MemoryTransport;

#[async_trait]
impl MailTransport for MemoryTransport {
    async fn deliver(&self, _: &MailDelivery) -> Result<(), MailError> {
        Ok(())
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "memory"
    }
}
