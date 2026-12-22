//! Transactional mail for nestrs.
//!
//! A mail is addressed to a [`Mailbox`] and carried as a [`MailMessage`], values
//! that refuse what no mail can hold, a header injection first; a failure is a
//! [`MailError`], which says whether sending again could end otherwise.

#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

/// This crate's span target — each mail sent, and the server reached in plaintext.
pub const TARGET: &str = "nest_rs::mail";

mod error;
mod mailbox;
mod message;

pub use error::MailError;
pub use mailbox::Mailbox;
pub use message::MailMessage;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::message::addressed;
}
