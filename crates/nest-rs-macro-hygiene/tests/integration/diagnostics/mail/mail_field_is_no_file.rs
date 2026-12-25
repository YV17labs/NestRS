//! A field no key writes is a file the mail carries, whatever a template names its rows.

use nest_rs::mail::mail;

#[mail(subject = "Hello {name}", text = "Hello")]
struct WelcomeMail {
    name: String,
    plan: u32,
}

#[mail(subject = "Hello", html)]
struct RowNamedMail {
    names: Vec<String>,
    count: u32,
}

fn main() {}
