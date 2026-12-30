//! Transactional mail for nestrs.
//!
//! A mail is a struct under `#[mail]`, written in the HTML template beside it or in
//! plain text, addressed to a [`Mailbox`] and carried as a [`MailMessage`], values that
//! refuse what no mail can hold, a header injection first; a failure is a
//! [`MailError`], which says whether sending again could end otherwise. It carries its
//! files as [`MailAttachment`]s, one the app made or one its storage holds, read when
//! the mail leaves.
//!
//! [`MailModule`] provides the [`Mailer`], which sends one at once through the
//! one [`MailTransport`] it is bound to: the one its URL names, or the app's own,
//! listed in its `providers`.
//!
//! An app opens as many mailers as it names, `MailModule<Newsletter>` each, and
//! one takes over from another by [`MailConfig::fallback`]. Mails are signed with
//! the keys of [`MailDkim`], the server is signed in to with a password or a
//! token ([`MailOAuth`], [`MailTokenSource`]), and [`MailRedirect`] sends a staging
//! deployment's to one address.
//!
//! With the feature `queue`, a mail pushed on `MailQueue`, or on the queue of a
//! mailer the app names, inside a unit of work commits with it, and
//! `MailQueueModule` sends it, each attempt under the same Message-ID. It waits
//! there encrypted, a secret it reveals included. With the feature `events`,
//! `MailSentEvent` and `MailFailedEvent` tell the app's bus how each mail ended.

#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

/// This crate's span target — each mail sent, and the server reached in plaintext.
pub const TARGET: &str = "nest_rs::mail";

mod attachment;
mod backend;
mod carrier;
mod config;
mod delivery;
mod dkim;
mod error;
#[cfg(feature = "events")]
mod failed_event;
mod folder;
mod headers;
mod instance;
mod locale;
mod mail;
mod mailbox;
mod mailer;
mod message;
mod message_id;
mod module;
mod oauth;
mod page;
mod plain;
mod preview;
#[cfg(feature = "queue")]
mod queue;
mod receipt;
mod redirect;
#[cfg(feature = "events")]
mod sent_event;
mod signer;
mod stored_files;
#[cfg(feature = "events")]
mod telling;
mod token;
mod token_source;
mod transport;
mod transports;

pub use attachment::MailAttachment;
pub use config::MailConfig;
pub use delivery::MailDelivery;
pub use dkim::MailDkim;
pub use error::MailError;
#[cfg(feature = "events")]
pub use failed_event::MailFailedEvent;
pub use mail::Mail;
pub use mailbox::Mailbox;
pub use mailer::Mailer;
pub use message::MailMessage;
#[cfg(feature = "queue")]
pub use message::MailQueue;
pub use message_id::MessageId;
pub use module::{MailModule, MailSetup};
pub use oauth::MailOAuth;
#[cfg(feature = "queue")]
pub use queue::MailQueueModule;
pub use receipt::MailReceipt;
pub use redirect::MailRedirect;
#[cfg(feature = "events")]
pub use sent_event::MailSentEvent;
pub use token::MailToken;
pub use token_source::MailTokenSource;
pub use transport::{BACKEND_REMEDY, MailTransport};

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use nest_rs_core::__private::default_locale;

    pub use crate::attachment::{MailFiles, ReadField, carried};
    pub use crate::locale::{MailLocale, page_in, read_in};
    pub use crate::mail::{MailText, SecretMailText, revealed, shown, written};
    pub use crate::mailer::sends;
    #[cfg(feature = "queue")]
    pub use crate::message::is_mail_queue;
    pub use crate::message::{MailParts, NAME_MAX, addressed};
    pub use crate::page::{Condition, Image, List, MailPage, Numeric, Piece};
    pub use crate::preview::preview;
    pub use crate::stored_files::StoredFiles;
    pub use crate::transport::SeatedTransport;
}

/// `order_shipped.html`, beside the file declaring the mail:
///
/// ```html
#[doc = include_str!("order_shipped.html")]
/// ```
///
/// ```
/// use nest_rs_core::Secret;
/// use nest_rs_mail::mail;
///
/// #[mail(subject = "Order {number} has shipped", html)]
/// pub struct OrderShippedMail {
///     pub name: String,
///     pub number: u32,
/// }
///
/// let mail = OrderShippedMail { name: "Ada".into(), number: 42 }.to("ada@acme.test")?;
/// assert_eq!(mail.subject(), "Order 42 has shipped");
/// assert_eq!(mail.link("Follow it").as_deref(), Some("https://acme.test/orders/42"));
/// assert!(mail.text().starts_with("Your order has shipped\n\nHello Ada, order 42"));
///
/// // The text reveals a secret only where the mail names it.
/// #[mail(subject = "Reset your password", text = "Your code is {code}", secrets(code))]
/// pub struct PasswordResetMail {
///     pub code: Secret<String>,
/// }
///
/// let mail = PasswordResetMail { code: "s3cr3t".into() }.to("ada@acme.test")?;
/// assert_eq!(mail.text(), "Your code is s3cr3t");
/// assert!(!format!("{mail:?}").contains("s3cr3t"));
/// # Ok::<(), nest_rs_mail::MailError>(())
/// ```
pub use nest_rs_mail_macros::mail;
