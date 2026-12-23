//! A key is written once.

use nest_rs::mail::mail;

#[mail(subject = "Hello", subject = "Hi", text = "Hello")]
struct WelcomeMail;

fn main() {}
