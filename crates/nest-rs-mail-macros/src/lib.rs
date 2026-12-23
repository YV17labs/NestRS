//! The `#[mail]` decorator, re-exported by `nest-rs-mail` and reached through
//! the umbrella as `nest_rs::mail::mail`.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use proc_macro::TokenStream;

mod mail;
mod placeholder;

/// Declares a mail: a struct with named fields, or a unit struct, whose fields
/// are the values its subject and its text write.
///
/// Keys:
///
/// - `subject = "Order {number} has shipped"` — required.
/// - `text = "Hello {name}…"` — required: the body, as plain text.
/// - `secrets(token)` — the fields holding a `Secret` the text reveals. The mail
///   is then sent at once and never pushed on a queue, whose store would keep
///   what it reveals.
///
/// `subject` and `text` are format strings over the struct's fields, written by
/// name (`{name}`, `{total:.2}`, `{{` for a brace), each field implementing
/// `Display`. A placeholder naming no field is a compile error, and so is a control
/// character among the words `subject` writes itself, or a NUL among `text`'s: no
/// mail holds either. The struct's name is stored with each mail, and holds 1 to
/// 128 letters, digits and `_`.
///
/// The struct is re-emitted unchanged, implements `Mail`, and gains
/// `to(&self, address)`: `Result<MailMessage, MailError>`, or
/// `Result<MailSecretMessage, MailError>` where `secrets(…)` is written.
#[proc_macro_attribute]
pub fn mail(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(mail::mail(args.into(), input.into())).into()
}
