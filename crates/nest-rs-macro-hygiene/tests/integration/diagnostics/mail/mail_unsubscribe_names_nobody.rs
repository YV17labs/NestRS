//! A URL by which every reader leaves says which one does.

use nest_rs::mail::mail;

#[mail(
    subject = "This week",
    text = "Hello",
    unsubscribe = "https://acme.test/leave"
)]
struct DigestMail;

fn main() {}
