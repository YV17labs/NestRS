//! A mail has a subject.

use nest_rs::mail::mail;

#[mail(text = "Hello")]
struct WelcomeMail;

fn main() {}
