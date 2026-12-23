//! `secrets` is a list of fields, not a value, and never an empty one.

use nest_rs::mail::mail;

#[mail(subject = "Reset", text = "{token}", secrets = "token")]
struct PasswordResetMail {
    token: String,
}

#[mail(subject = "Reset", text = "{token}", secrets())]
struct EmailChangeMail {
    token: String,
}

fn main() {}
