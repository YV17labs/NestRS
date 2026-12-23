//! `secrets(…)` names a field once, and one the text writes.

use nest_rs::mail::mail;

#[mail(subject = "Reset", text = "{token}", secrets(tokn, token, token, spare))]
struct PasswordResetMail {
    token: nest_rs::core::Secret<String>,
    spare: nest_rs::core::Secret<String>,
}

fn main() {}
