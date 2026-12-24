use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::signer::MailSigner;
use crate::stored_files::{self, StoredFiles};
use crate::{MailError, MailMessage, Mailbox, MessageId};

/// One attempt at a mail, as [`Mailer`](crate::Mailer) hands it to the
/// transport: the mail, who sends it and the Message-ID it goes under.
///
/// `Debug` prints the Message-ID and the mail's type alone.
pub struct MailDelivery {
    pub(crate) message_id: MessageId,
    pub(crate) from: Mailbox,
    pub(crate) message: MailMessage,
    /// The mail in the place of `message`, where every mail goes to one address.
    pub(crate) redirected: Option<MailMessage>,
    pub(crate) return_path: Option<Mailbox>,
    pub(crate) signer: Option<Arc<MailSigner>>,
    pub(crate) queued: bool,
}

impl MailDelivery {
    /// The identifier the mail goes under, the same on every attempt at one
    /// queued mail.
    pub fn message_id(&self) -> &MessageId {
        &self.message_id
    }

    /// Who sends it: the mail's own sender, else the configured one.
    pub fn from(&self) -> &Mailbox {
        &self.from
    }

    /// Where a failed delivery is reported, SMTP's `MAIL FROM`: the configured
    /// return path, else who sends it.
    pub fn return_path(&self) -> &Mailbox {
        self.return_path.as_ref().unwrap_or(&self.from)
    }

    /// The mail, its recipients the ones it goes to: where the mailer redirects its
    /// mails, that one address. Each file it carries is read. What it holds may be a
    /// secret: nothing of it is logged.
    pub fn message(&self) -> &MailMessage {
        self.redirected.as_ref().unwrap_or(&self.message)
    }

    /// The mail as the app wrote it, whoever it goes to.
    pub(crate) const fn as_written(&self) -> &MailMessage {
        &self.message
    }

    /// Read each file the mail names by its key where `stored` keeps it, within `wait`.
    pub(crate) async fn read(
        &mut self,
        stored: Option<&dyn StoredFiles>,
        wait: Duration,
    ) -> Result<(), MailError> {
        stored_files::read(self.message.attachments_mut(), stored, wait).await?;
        if let Some(redirected) = &mut self.redirected {
            let read = self.message.attachments();
            redirected.attachments_mut().clone_from_slice(read);
        }
        Ok(())
    }

    /// What signs it where it leaves by SMTP: the mailer's own keys, whichever server
    /// takes it.
    pub(crate) fn signer(&self) -> Option<&MailSigner> {
        self.signer.as_deref()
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
    use crate::message::{MailParts, addressed};

    #[test]
    fn debug_prints_the_message_id_and_the_mails_type_alone() {
        let from: Mailbox = "Acme <no-reply@acme.test>".parse().expect("an address");
        let message = addressed(
            "WelcomeMail",
            "ada@home.test",
            MailParts {
                subject: "Subject-marked".into(),
                text: "Text-marked".into(),
                ..MailParts::default()
            },
        )
        .expect("a mail");
        let delivery = MailDelivery {
            message_id: MessageId::of("0190", &from),
            from,
            message,
            redirected: None,
            return_path: None,
            signer: None,
            queued: false,
        };
        let printed = format!("{delivery:?}");
        assert!(printed.contains("<0190@acme.test>"), "{printed}");
        assert!(printed.contains("WelcomeMail"), "{printed}");
        for marked in ["marked", "ada", "no-reply", "home"] {
            assert!(!printed.contains(marked), "{printed}");
        }
    }
}
