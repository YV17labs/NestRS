use std::fmt;

use nest_rs_core::Secret;

use crate::{MailMessage, Mailbox, MessageId};

/// One attempt at a mail, as [`Mailer`](crate::Mailer) hands it to the
/// transport: the mail, who sends it and the Message-ID it goes under.
///
/// `Debug` prints the Message-ID alone.
pub struct MailDelivery {
    message_id: MessageId,
    from: Mailbox,
    message: Secret<MailMessage>,
}

impl MailDelivery {
    pub(crate) fn new(message_id: MessageId, from: Mailbox, message: Secret<MailMessage>) -> Self {
        Self {
            message_id,
            from,
            message,
        }
    }

    /// The identifier the mail goes under, the same on every attempt at one
    /// queued mail.
    pub fn message_id(&self) -> &MessageId {
        &self.message_id
    }

    pub(crate) fn into_message_id(self) -> MessageId {
        self.message_id
    }

    /// Who sends it: the mail's own sender, else the configured one.
    pub fn from(&self) -> &Mailbox {
        &self.from
    }

    /// The mail. What it holds may be a secret: nothing of it is logged.
    pub fn message(&self) -> &MailMessage {
        self.message.expose_secret()
    }
}

impl fmt::Debug for MailDelivery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailDelivery")
            .field("message_id", &self.message_id)
            .field("message", &self.message)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::addressed;

    #[test]
    fn debug_prints_the_message_id_alone() {
        let from: Mailbox = "Acme <no-reply@acme.test>".parse().expect("an address");
        let message = addressed(
            "WelcomeMail",
            "ada@home.test",
            "Subject-marked".into(),
            "Text-marked".into(),
        )
        .expect("a mail");
        let delivery = MailDelivery::new(MessageId::of("0190", &from), from, message.into());
        let printed = format!("{delivery:?}");
        assert!(printed.contains("<0190@acme.test>"), "{printed}");
        for marked in ["marked", "ada", "no-reply", "home"] {
            assert!(!printed.contains(marked), "{printed}");
        }
    }
}
