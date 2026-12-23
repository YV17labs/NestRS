use std::fmt::Display;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::__private::shorten;
use nest_rs_core::{Unanswered, within};
use uuid::Uuid;

use crate::{
    MailDelivery, MailError, MailSecretMessage, MailTransport, Mailbox, MessageId, TARGET,
};

/// Sends a mail at once, through the transport the app is bound to.
///
/// [`MailModule`](crate::MailModule) provides it. A mail sent here leaves
/// whatever becomes of the unit of work around it; one that must commit with the
/// unit is pushed on the queue instead.
///
/// ```
/// use std::sync::Arc;
/// use nest_rs_core::injectable;
/// use nest_rs_mail::{MailError, Mailer, mail};
///
/// #[mail(subject = "Your code", text = "Your code is {code}")]
/// pub struct SignInCodeMail {
///     pub code: u32,
/// }
///
/// #[injectable]
/// pub struct SignInService {
///     #[inject]
///     mailer: Arc<Mailer>,
/// }
///
/// impl SignInService {
///     pub async fn send_code(&self, email: &str, code: u32) -> Result<(), MailError> {
///         self.mailer.send(SignInCodeMail { code }.to(email)?).await?;
///         Ok(())
///     }
/// }
/// ```
pub struct Mailer {
    transport: Arc<dyn MailTransport>,
    from: Mailbox,
    send_timeout: Duration,
}

impl Mailer {
    pub(crate) fn new(
        transport: Arc<dyn MailTransport>,
        from: Mailbox,
        send_timeout: Duration,
    ) -> Self {
        Self {
            transport,
            from,
            send_timeout,
        }
    }

    /// Send `mail`, a [`MailMessage`](crate::MailMessage) or a
    /// [`MailSecretMessage`], and answer the Message-ID it left under, once the
    /// server accepted it for every recipient: at most
    /// [`send_timeout`](crate::MailConfig::send_timeout).
    ///
    /// A refusal reached no recipient. Past the bound, or on a connection lost
    /// while the server answers the message, the mail may have left. The error
    /// says whether sending again could end otherwise.
    pub async fn send(&self, mail: impl Into<MailSecretMessage>) -> Result<MessageId, MailError> {
        self.deliver(Uuid::now_v7(), mail.into(), self.send_timeout, false)
            .await
    }

    /// Send a mail the queue kept, under the Message-ID its job's `id` gives and
    /// within `wait`.
    #[cfg(feature = "queue")]
    pub(crate) async fn send_queued(
        &self,
        id: impl Display,
        mail: crate::MailMessage,
        wait: Duration,
    ) -> Result<MessageId, MailError> {
        self.deliver(id, mail.into(), wait, true).await
    }

    /// Send `mail` under the Message-ID `id` gives, within `wait`.
    async fn deliver(
        &self,
        id: impl Display,
        mail: MailSecretMessage,
        wait: Duration,
        queued: bool,
    ) -> Result<MessageId, MailError> {
        let message = mail.expose_secret();
        if message.is_newer() {
            return Err(MailError::NewerFormat);
        }
        let from = message.from().unwrap_or(&self.from).clone();
        let delivery = MailDelivery::new(MessageId::of(id, &from), from, mail, queued);
        let message = delivery.message();
        match within(wait, async { self.transport.deliver(&delivery).await }).await {
            Ok(accepted) => accepted?,
            Err(Unanswered::Panicked(payload)) => {
                nest_rs_core::contained_panic!(
                    target: TARGET,
                    payload.as_ref(),
                    "the mail transport panicked",
                    mail = message.name(),
                    backend = %self.backend(),
                );
                return Err(MailError::Panicked);
            }
            Err(_) => return Err(MailError::Unanswered { within: wait }),
        }
        tracing::debug!(
            target: TARGET,
            mail = message.name(),
            backend = %self.backend(),
            recipients = message.recipients().len(),
            message_id = %delivery.message_id(),
            "mail sent",
        );
        Ok(delivery.into_message_id())
    }

    /// The transport as a line names it.
    fn backend(&self) -> String {
        shorten(self.transport.name())
    }

    pub(crate) const fn send_timeout(&self) -> Duration {
        self.send_timeout
    }

    pub(crate) async fn close(&self) -> Result<(), MailError> {
        self.transport.close().await
    }
}
