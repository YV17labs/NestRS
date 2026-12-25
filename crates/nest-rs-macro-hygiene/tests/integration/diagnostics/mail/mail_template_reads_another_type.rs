//! What a template writes, asks and goes over is said by its line and its column where its
//! type is none of these, and so is a field no row has.

use nest_rs::mail::mail;

#[mail(subject = "Hello", html)]
struct WrongTypesMail {
    note: Option<String>,
    count: u32,
    author: Author,
    names: String,
}

struct Author {
    name: String,
}

fn main() {}
