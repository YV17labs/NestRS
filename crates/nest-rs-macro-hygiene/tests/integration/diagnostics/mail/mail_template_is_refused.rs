//! A template's mistakes are said at once, each at its own line and column, and nothing is
//! said that follows from one.

use nest_rs::mail::mail;

#[mail(subject = "Hello", html, secrets(link))]
struct UnknownFieldMail {
    name: String,
    link: nest_rs::core::Secret<String>,
}

#[mail(subject = "Hello", html)]
struct NoSuchFileMail;

fn main() {}
