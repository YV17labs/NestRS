//! Each language a mail names is a tag, said by `subject` and `text` alike and read off a
//! field, and has a template of its own: all a mail does wrong is said at once.

use nest_rs::mail::mail;

#[mail(subject("en" = "Hello", "pt_BR" = "Bom dia", "EN" = "Hi"), text = "Hello")]
struct NoTagMail;

#[mail(subject("en" = "Hello", "fr" = "Bonjour"), text("en" = "Hello"))]
struct UnequalMail {
    language: String,
}

#[mail(subject("en" = "Hello", "fr" = "Bonjour"), text("en" = "Hello", "fr" = "Bonjour"))]
struct UnsaidMail;

#[mail(subject("en" = "Hello", "fr" = "Bonjour"), text("en" = "Hello", "fr" = "Bonjour"))]
struct WrongTypeMail {
    language: u32,
}

#[mail(subject("en" = "Hello", "fr" = "Bonjour", "de" = "Hallo"), html)]
struct UntranslatedMail {
    language: String,
}

#[mail(subject = "Hello", html)]
struct StrayMail;

#[mail(subject("en" = "Hello"), html)]
struct OwnMail {
    language: String,
}

#[mail(subject = "Hello", text("en" = "Hello", "fr" = "Bonjour"))]
struct PlainMail;

#[mail(subject(en = "Hello"), html)]
struct UnquotedMail;

fn main() {}
