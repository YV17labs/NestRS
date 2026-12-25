//! A template is refused at its own line and column, one refusal a mail.

use nest_rs::mail::mail;

#[mail(subject = "Hello", html)]
struct UnknownFieldMail {
    name: String,
}

#[mail(subject = "Hello", html)]
struct NoSuchFileMail;

fn main() {}
