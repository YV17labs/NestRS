//! A field no key writes is a file the mail carries.

use nest_rs::mail::mail;

#[mail(subject = "Hello {name}", text = "Hello")]
struct WelcomeMail {
    name: String,
    plan: u32,
}

fn main() {}
