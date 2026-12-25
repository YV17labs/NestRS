//! What a template writes, asks and goes over is said by its line and its column where its
//! type is none of these, and so are a field its type has not and one of an `Option`.

use nest_rs::mail::mail;

#[mail(subject = "Hello", html)]
struct WrongTypesMail {
    note: Option<String>,
    count: u32,
    author: Author,
    names: String,
    writer: Option<Author>,
}

struct Author {
    name: String,
}

fn main() {}
