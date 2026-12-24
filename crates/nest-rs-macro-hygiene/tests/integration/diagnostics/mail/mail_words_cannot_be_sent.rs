//! A subject and a header hold no control character and a text no NUL, so a literal
//! writing one itself is refused, each at once.

use nest_rs::mail::mail;

#[mail(
    subject = "Your order\nhas shipped",
    text = "Hello {name}\0",
    unsubscribe = "https://acme.test/{name}\n",
    headers("X-Order" = "42\t")
)]
pub struct OrderShippedMail {
    pub name: String,
}

fn main() {}
