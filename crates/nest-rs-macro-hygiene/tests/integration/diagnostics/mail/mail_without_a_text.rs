//! A mail has a text.

use nest_rs::mail::mail;

#[mail(subject = "Hello")]
struct WelcomeMail;

fn main() {}
