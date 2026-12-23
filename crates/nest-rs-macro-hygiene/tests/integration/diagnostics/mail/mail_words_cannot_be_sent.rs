//! A subject holds no control character and a text no NUL, so a literal writing one
//! itself is refused, both at once.

use nest_rs::mail::mail;

#[mail(subject = "Your order\nhas shipped", text = "Hello {name}\0")]
pub struct OrderShippedMail {
    pub name: String,
}

fn main() {}
