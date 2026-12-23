use nest_rs::mail::mail;

#[mail(
    subject = "Your post is published",
    text = "Hello {author},\n\nYour post \"{title}\" is now published.\n"
)]
pub struct PostPublishedMail<'a> {
    pub author: &'a str,
    pub title: &'a str,
}
