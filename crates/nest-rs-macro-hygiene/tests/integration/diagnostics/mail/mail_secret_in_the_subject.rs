//! A subject is shown where a text is not, so no secret is written in one.

use nest_rs::mail::mail;

#[mail(subject = "Reset {token}", text = "{token}", secrets(token))]
struct PasswordResetMail {
    token: nest_rs::core::Secret<String>,
}

fn main() {}
