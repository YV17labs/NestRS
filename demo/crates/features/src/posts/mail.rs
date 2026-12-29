use nest_rs::i18n::{Locale, t};
use nest_rs::mail::{MailAttachment, mail};

#[mail(subject = t!("posts.published"), html)]
pub struct PostPublishedMail<'a> {
    pub locale: Option<Locale>,
    pub author: &'a str,
    pub title: &'a str,
    pub copy: MailAttachment,
}
