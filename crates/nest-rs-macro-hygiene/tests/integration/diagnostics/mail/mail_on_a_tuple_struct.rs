//! A tuple struct's fields have a position and no name to write them by.

use nest_rs::mail::mail;

#[mail(subject = "Hello", text = "Hello")]
struct WelcomeMail(String);

fn main() {}
