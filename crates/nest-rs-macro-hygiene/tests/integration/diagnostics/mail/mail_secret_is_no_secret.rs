//! A field `secrets(…)` names holds a `Secret`.

use nest_rs::mail::mail;

#[mail(subject = "Reset", text = "{token}", secrets(token))]
struct PasswordResetMail {
    token: String,
}

fn main() {}
