//! `#[mail]` on each shape it takes: named fields, a generic struct, a unit
//! struct, and one revealing a `Secret`.

use nest_rs::core::Secret;
use nest_rs::mail::{MailError, MailMessage, MailSecretMessage, mail};

#[mail(
    subject = "Your post is published",
    text = "Hello {author}, {title:>10}"
)]
pub struct HygienePublishedMail<'a> {
    pub author: &'a str,
    pub title: String,
}

#[mail(subject = "Your order", text = "{total}")]
pub struct HygieneOrderMail<T: std::fmt::Display> {
    pub total: T,
}

#[mail(subject = "Maintenance", text = "The service stops at midnight.")]
pub struct HygieneNoticeMail;

#[mail(subject = "Reset your password", text = "{token}", secrets(token))]
pub struct HygieneResetMail {
    pub token: Secret<String>,
}

/// What each `to` answers, by type.
pub fn addressed(address: &str) -> Result<([MailMessage; 3], MailSecretMessage), MailError> {
    let published = HygienePublishedMail {
        author: "Ada",
        title: "Engines".into(),
    };
    let order = HygieneOrderMail { total: 1 };
    let reset = HygieneResetMail { token: "t".into() };
    Ok((
        [
            published.to(address)?,
            order.to(address)?,
            HygieneNoticeMail.to(address)?,
        ],
        reset.to(address)?,
    ))
}
