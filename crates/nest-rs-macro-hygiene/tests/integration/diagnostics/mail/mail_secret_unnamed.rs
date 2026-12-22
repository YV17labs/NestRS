//! A `Secret` is written by a mail naming it in `secrets(…)`, and by no other.

use nest_rs::core::Secret;
use nest_rs::mail::mail;

#[mail(subject = "Reset", text = "{token}")]
struct PasswordResetMail {
    token: Secret<String>,
}

fn main() {}
