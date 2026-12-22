//! A brace left open is `format!`'s to refuse, at the literal.

use nest_rs::mail::mail;

#[mail(subject = "Hello", text = "Hello {author")]
struct PostPublishedMail {
    author: String,
}

fn main() {}
