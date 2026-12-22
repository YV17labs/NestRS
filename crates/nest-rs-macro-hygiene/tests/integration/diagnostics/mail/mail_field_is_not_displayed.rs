//! A field a mail writes implements `Display`.

use nest_rs::mail::mail;

struct Money(u32);

#[mail(subject = "Your receipt", text = "{total}")]
struct ReceiptMail {
    total: Money,
}

fn main() {}
