use nest_rs::i18n::t;
use nest_rs::mail::{MailAttachment, mail};

#[mail(subject = t!("posts.published"), html)]
pub struct PostPublishedMail<'a> {
    pub locale: Option<&'a str>,
    pub author: &'a str,
    pub title: &'a str,
    pub copy: MailAttachment,
}
