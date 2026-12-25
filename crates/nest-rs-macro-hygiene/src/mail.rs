//! `#[mail]` on each shape it takes: named fields, a generic struct, a unit
//! struct, one revealing a `Secret`, one writing every key and carrying files, one whose
//! template reads a value each way it can, and one written in two languages.

use nest_rs::core::Secret;
use nest_rs::mail::{MailAttachment, MailError, MailMessage, mail};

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

#[mail(
    subject = "Re: {topic}",
    text = "{topic}",
    unsubscribe = "https://acme.test/leave/{reader}",
    in_reply_to = "{question}",
    headers("X-Topic" = "{topic}", "X-Priority" = "1")
)]
pub struct HygieneAnswerMail<'a> {
    pub topic: &'a str,
    pub reader: u32,
    pub question: String,
    pub invoice: MailAttachment,
    pub terms: Option<MailAttachment>,
    pub photos: Vec<MailAttachment>,
}

#[mail(subject = "Your week", html, secrets(link))]
pub struct HygieneDigestMail<'a> {
    pub name: &'a str,
    pub link: Secret<String>,
    pub note: Option<String>,
    pub posts: Vec<HygienePost<'a>>,
    pub chart: MailAttachment,
    pub report: MailAttachment,
}

pub struct HygienePost<'a> {
    pub title: &'a str,
    pub score: f64,
}

#[mail(
    subject("en" = "Welcome, {name}", "pt-BR" = "Bem-vinda, {name}"),
    text("pt-BR" = "Olá, {name}", "en" = "Hello, {name}"),
    html
)]
pub struct HygieneWelcomeMail {
    pub name: String,
    pub language: Option<String>,
}

/// What each `to` answers, by type.
pub fn addressed(address: &str) -> Result<[MailMessage; 7], MailError> {
    let published = HygienePublishedMail {
        author: "Ada",
        title: "Engines".into(),
    };
    let order = HygieneOrderMail { total: 1 };
    let reset = HygieneResetMail { token: "t".into() };
    let answer = HygieneAnswerMail {
        topic: "Engines",
        reader: 1,
        question: "<1@acme.test>".into(),
        invoice: MailAttachment::new("invoice.pdf", "%PDF"),
        terms: None,
        photos: Vec::new(),
    };
    let digest = HygieneDigestMail {
        name: "Ada",
        link: "https://acme.test".into(),
        note: None,
        posts: vec![HygienePost {
            title: "Engines",
            score: 0.5,
        }],
        chart: MailAttachment::new("chart.png", "PNG"),
        report: MailAttachment::new("report.pdf", "%PDF"),
    };
    let welcome = HygieneWelcomeMail {
        name: "Ada".into(),
        language: None,
    };
    Ok([
        published.to(address)?,
        order.to(address)?,
        HygieneNoticeMail.to(address)?,
        reset.to(address)?,
        answer.to(address)?,
        digest.to(address)?,
        welcome.to(address)?,
    ])
}
