//! A placeholder is a field's name: every one that is not is refused at once,
//! in the subject as in the text, and so is a field between a template's braces.

use nest_rs::mail::mail;

#[mail(subject = "Hello {}", text = "Hello {autor}, {0}, {title:width$}, {title:.*}")]
struct PostPublishedMail {
    author: String,
    title: String,
}

#[mail(subject = "Hello", text = "Hello {name}")]
struct MaintenanceMail;

#[mail(subject = "Hello {{ name }}", text = "Hello {{{name}}}, {{x}}")]
struct WelcomeMail {
    name: String,
}

fn main() {}
