//! What a template writes is said by its line and its column where no `Display` says it, and
//! so is a field its value has not.

use nest_rs::mail::mail;

#[mail(subject = "Hello", html)]
struct WrongTypesMail {
    note: Option<String>,
    author: Author,
}

struct Author {
    name: String,
}

fn main() {}
