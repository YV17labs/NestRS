use crate::{MailDelivery, MessageId};

/// What a [`MailTransport`](crate::MailTransport) answers of a mail its server took, and
/// [`Mailer::send`](crate::Mailer::send) of the mail it sent: the Message-ID it left
/// under, and what the server named it by, where it said.
///
/// That identifier is the one a provider's webhooks repeat. It stands beside the
/// Message-ID, never in its place, and on a line and in an event, so it names no one.
///
/// ```
/// use nest_rs_mail::{MailDelivery, MailReceipt};
///
/// fn accepted(delivery: &MailDelivery, named: &str) -> MailReceipt {
///     MailReceipt::new(delivery).with_backend_id(named)
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MailReceipt {
    message_id: MessageId,
    backend_id: Option<String>,
}

impl MailReceipt {
    /// The receipt of `delivery`, whose server gave it no identifier of its own.
    pub fn new(delivery: &MailDelivery) -> Self {
        Self {
            message_id: delivery.message_id().clone(),
            backend_id: None,
        }
    }

    /// The same receipt, the mail named `id` by the server that took it.
    #[must_use]
    pub fn with_backend_id(self, id: impl Into<String>) -> Self {
        Self {
            backend_id: Some(id.into()),
            ..self
        }
    }

    /// The Message-ID the mail left under.
    pub const fn message_id(&self) -> &MessageId {
        &self.message_id
    }

    /// What the server that took the mail named it by, where it said.
    pub fn backend_id(&self) -> Option<&str> {
        self.backend_id.as_deref()
    }
}
