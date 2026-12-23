use crate::MessageId;

/// A mail given up, refused for good or failed at its last attempt, told on the app's
/// bus by its mailer under the rules of [`MailSentEvent`](crate::MailSentEvent).
///
/// A queued mail tells it from its last attempt: one its queue buried without running it,
/// or whose failure an app's own interceptor answered, tells nothing.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct MailFailedEvent {
    /// The mail, by the name of its type.
    pub mail: String,
    /// The Message-ID it would have left under.
    pub message_id: MessageId,
    /// Whether it was refused for good, rather than for now.
    pub permanent: bool,
}
