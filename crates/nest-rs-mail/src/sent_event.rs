use crate::MessageId;

/// A mail the server accepted for every recipient, told on the app's bus by the mailer
/// that sent it.
///
/// Its listeners run under the sender's scope, on the pool in place of its transaction,
/// and nobody waits for them: neither the send nor the job of a queued mail. A shutdown
/// gives three seconds to those still running.
///
/// A mail built, stored or sent by a listener of a mail's end tells no event of its own.
/// One that listener has a job of the app's own send does, so that job must not send
/// another at each.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct MailSentEvent {
    /// The mail, by the name of its type.
    pub mail: String,
    /// The Message-ID it left under.
    pub message_id: MessageId,
    /// What the server that took it named it by, where it said: the identifier a
    /// provider's webhooks repeat.
    pub backend_id: Option<String>,
}
