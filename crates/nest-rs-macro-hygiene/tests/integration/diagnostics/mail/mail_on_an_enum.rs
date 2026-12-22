//! A mail is one struct, so an enum is refused by its shape.

use nest_rs::mail::mail;

#[mail(subject = "Hello", text = "Hello")]
enum WelcomeMail {
    First,
}

fn main() {}
