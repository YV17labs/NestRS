//! A mail's name is stored with it, so one longer than 128 characters, or holding a
//! character that is neither a letter, a digit nor `_`, is refused beside whatever
//! else its declaration gets wrong.

use nest_rs::mail::mail;

#[mail(subject = "Hello", text = "Hello")]
pub struct AaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaMail;

#[mail(subject = "Hello {name}", text = "Hello")]
pub struct Col·leccióMail;

fn main() {}
