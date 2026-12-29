//! A mail said in several languages says which its reader reads, holds its subject and its
//! text to one way of being said, and has a page a language: all a mail does wrong is said
//! at once.

use nest_rs::mail::mail;

#[mail(subject = t!("mails.hello"), text = t!("mails.hello"))]
struct UnsaidMail;

#[mail(subject = "Hello", text = t!("mails.hello"))]
struct UnequalMail;

#[mail(subject = t!("mails.hello", locale = locale), text = "Hello")]
struct NamedMail {
    locale: String,
}

#[mail(subject = t!("mails.hello", locale), text = t!("mails.hello"))]
struct ShortlyNamedMail {
    locale: String,
}

#[mail(subject = t!("mails.hello", token), text = t!("mails.hello"), secrets(token))]
struct SecretMail {
    locale: String,
    token: nest_rs::core::Secret<String>,
}

#[mail(subject = "Hello", html)]
struct StrayMail;

#[mail(subject = t!("mails.hello"), html)]
struct UntranslatedMail {
    locale: String,
}

#[mail(subject = format!("Hello"), text = "Hello")]
struct MadeMail;

#[mail(subject("en" = "Hello", "fr" = "Bonjour"), text = "Hello")]
struct ListedMail;

fn main() {}
