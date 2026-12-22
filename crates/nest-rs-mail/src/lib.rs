//! Transactional mail for nestrs.
//!
//! A mail is a struct under `#[mail]`, addressed to a [`Mailbox`] and carried as
//! a [`MailMessage`], values that refuse what no mail can hold, a header
//! injection first; a failure is a [`MailError`], which says whether sending
//! again could end otherwise.

#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

/// This crate's span target — each mail sent, and the server reached in plaintext.
pub const TARGET: &str = "nest_rs::mail";

mod error;
mod mail;
mod mailbox;
mod message;

pub use error::MailError;
pub use mail::Mail;
pub use mailbox::Mailbox;
pub use message::MailMessage;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::mail::{MailText, SecretMailText, revealed, shown, written};
    pub use crate::message::addressed;

    pub use nest_rs_core::Secret;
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
/// assert_eq!(format!("{mail:?}"), "<redacted>");
/// # Ok::<(), nest_rs_mail::MailError>(())
/// ```
pub use nest_rs_mail_macros::mail;
