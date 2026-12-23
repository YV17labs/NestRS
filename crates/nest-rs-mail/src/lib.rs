//! Transactional mail for nestrs.
//!
//! A mail is a struct under `#[mail]`, addressed to a [`Mailbox`] and carried as
//! a [`MailMessage`], values that refuse what no mail can hold, a header
//! injection first; a failure is a [`MailError`], which says whether sending
//! again could end otherwise.
//!
//! [`MailModule`] provides the [`Mailer`], which sends one at once through the
//! one [`MailTransport`] the app is bound to: the one its URL names, or a
//! vendor's, declared by a module of its own with [`BACKEND_REMEDY`]. A mail
//! revealing a secret is a [`MailSecretMessage`], which is only ever sent so.
//!
//! With the feature `queue`, a mail pushed on `MailQueue` inside a unit of work
//! commits with it, and `MailQueueModule` sends it, each attempt under the same
//! Message-ID.

#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

/// This crate's span target — each mail sent, and the server reached in plaintext.
pub const TARGET: &str = "nest_rs::mail";

mod backend;
mod config;
mod delivery;
mod error;
mod mail;
mod mailbox;
mod mailer;
mod message;
mod message_id;
mod module;
#[cfg(feature = "queue")]
mod queue;
mod secret_message;
mod transport;
mod transports;

pub use config::MailConfig;
pub use delivery::MailDelivery;
pub use error::MailError;
pub use mail::Mail;
pub use mailbox::Mailbox;
pub use mailer::Mailer;
pub use message::MailMessage;
#[cfg(feature = "queue")]
pub use message::MailQueue;
pub use message_id::MessageId;
pub use module::{MailModule, MailSetup};
#[cfg(feature = "queue")]
pub use queue::MailQueueModule;
pub use secret_message::MailSecretMessage;
pub use transport::{BACKEND_REMEDY, MailTransport};

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::mail::{MailText, SecretMailText, revealed, shown, written};
    pub use crate::message::{NAME_MAX, addressed};
}

/// ```
/// use nest_rs_core::Secret;
/// use nest_rs_mail::mail;
///
/// #[mail(subject = "Order {number} has shipped", text = "Hello {name},\n\nIt left today.\n")]
/// pub struct OrderShippedMail {
///     pub name: String,
///     pub number: u32,
/// }
///
/// let mail = OrderShippedMail { name: "Ada".into(), number: 42 }.to("ada@acme.test")?;
/// assert_eq!(mail.subject(), "Order 42 has shipped");
/// assert_eq!(mail.text(), "Hello Ada,\n\nIt left today.\n");
///
/// // A mail revealing a secret is one: it is sent at once, and prints nothing.
/// #[mail(subject = "Reset your password", text = "Your code is {code}", secrets(code))]
/// pub struct PasswordResetMail {
///     pub code: Secret<String>,
/// }
///
/// let mail = PasswordResetMail { code: "s3cr3t".into() }.to("ada@acme.test")?;
/// assert_eq!(format!("{mail:?}"), "MailSecretMessage(<redacted>)");
/// # Ok::<(), nest_rs_mail::MailError>(())
/// ```
pub use nest_rs_mail_macros::mail;
