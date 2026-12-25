use nest_rs::mail::{MailAttachment, mail};

#[mail(subject = "Your post is published", html)]
pub struct PostPublishedMail<'a> {
    pub author: &'a str,
    pub title: &'a str,
    pub copy: MailAttachment,
}
