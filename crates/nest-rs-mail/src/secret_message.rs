use nest_rs_core::Secret;

use crate::{MailError, MailMessage, Mailbox};

/// One mail revealing a secret, as the `to` of a `#[mail]` naming `secrets(…)`
/// answers it: `Mailer` sends it at once, and no queue takes it, whose store
/// would keep what it reveals.
///
/// `Debug` prints none of it: [`expose_secret`](Self::expose_secret) is the one
/// read.
///
/// ```
/// use nest_rs_core::Secret;
/// use nest_rs_mail::mail;
///
/// #[mail(subject = "Reset your password", text = "Your code is {code}", secrets(code))]
/// pub struct PasswordResetMail {
///     pub code: Secret<String>,
/// }
///
/// let mail = PasswordResetMail { code: "s3cr3t".into() }
///     .to("ada@acme.test")?
///     .with_reply_to("help@acme.test")?;
/// assert_eq!(format!("{mail:?}"), "MailSecretMessage(<redacted>)");
/// # Ok::<(), nest_rs_mail::MailError>(())
/// ```
#[derive(Clone, Debug)]
#[must_use = "a mail leaves once it is sent"]
pub struct MailSecretMessage(Secret<MailMessage>);

impl MailSecretMessage {
    /// This mail, a copy added as [`MailMessage::with_cc`] adds one.
    pub fn with_cc(
        self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.with(|mail| mail.with_cc(address))
    }

    /// This mail, a blind copy added as [`MailMessage::with_bcc`] adds one.
    pub fn with_bcc(
        self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.with(|mail| mail.with_bcc(address))
    }

    /// This mail, its answers going where [`MailMessage::with_reply_to`] sends them.
    pub fn with_reply_to(
        self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.with(|mail| mail.with_reply_to(address))
    }

    /// This mail, its sender set as [`MailMessage::with_from`] sets it.
    pub fn with_from(
        self,
        address: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> Result<Self, MailError> {
        self.with(|mail| mail.with_from(address))
    }

    /// The mail itself, for the call that needs it.
    pub const fn expose_secret(&self) -> &MailMessage {
        self.0.expose_secret()
    }

    fn with(
        self,
        change: impl FnOnce(MailMessage) -> Result<MailMessage, MailError>,
    ) -> Result<Self, MailError> {
        change(self.0.expose_secret().clone()).map(Self::from)
    }
}

impl From<MailMessage> for MailSecretMessage {
    fn from(mail: MailMessage) -> Self {
        Self(Secret::new(mail))
    }
}
