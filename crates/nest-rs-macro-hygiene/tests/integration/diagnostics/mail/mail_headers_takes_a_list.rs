//! `headers` is a list of names, each with what it says.

use nest_rs::mail::mail;

#[mail(subject = "Hello", text = "Hello", headers = "X-Order")]
struct WelcomeMail;

#[mail(subject = "Hello", text = "Hello", headers())]
struct EmptyMail;

#[mail(subject = "Hello", text = "Hello", headers(X_Order = "42"))]
struct NamedMail;

fn main() {}
