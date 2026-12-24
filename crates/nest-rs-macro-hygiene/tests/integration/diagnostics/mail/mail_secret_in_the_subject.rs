//! A subject and a header are shown where a text is not, so no secret is written in one.

use nest_rs::mail::mail;

#[mail(
    subject = "Reset {token}",
    text = "{token}",
    headers("X-Token" = "{token}"),
    secrets(token)
)]
struct PasswordResetMail {
    token: nest_rs::core::Secret<String>,
}

fn main() {}
