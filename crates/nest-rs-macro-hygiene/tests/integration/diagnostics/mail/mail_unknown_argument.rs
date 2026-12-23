//! A key `#[mail]` does not take is refused, naming what it does.

use nest_rs::mail::mail;

#[mail(subject = "Hello", text = "Hello", from = "ada@acme.test")]
struct WelcomeMail;

fn main() {}
