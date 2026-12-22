//! A placeholder is a field's name: every one that is not is refused at once,
//! in the subject as in the text.

use nest_rs::mail::mail;

#[mail(subject = "Hello {}", text = "Hello {autor}, {0}, {title:width$}, {title:.*}")]
struct PostPublishedMail {
    author: String,
    title: String,
}

#[mail(subject = "Hello", text = "Hello {name}")]
struct MaintenanceMail;

fn main() {}
