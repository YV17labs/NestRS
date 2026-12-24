//! `headers(…)` names a header once, and none the mail, its server or another key writes.

use nest_rs::mail::mail;

#[mail(
    subject = "Hello",
    text = "Hello",
    headers(
        "Bcc" = "eve@acme.test",
        "content-type" = "text/html",
        "References" = "<1@acme.test>",
        "X Order" = "42",
        "X-Order" = "42",
        "x-order" = "43",
    )
)]
struct WelcomeMail;

fn main() {}
