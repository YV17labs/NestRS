//! The `#[mail]` decorator, re-exported by `nest-rs-mail` and reached through
//! the umbrella as `nest_rs::mail::mail`.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use proc_macro::TokenStream;

mod mail;
mod placeholder;

/// Declares a mail: a struct with named fields, or a unit struct, whose fields
/// are the values its keys write and the files it carries.
///
/// Keys:
///
/// - `subject = "Order {number} has shipped"` — required.
/// - `text = "Hello {name}…"` — required: the body, as plain text.
/// - `unsubscribe = "{link}"` — the `https` link its reader leaves a list by, in one
///   click (RFC 8058).
/// - `in_reply_to = "{thread}"` — the message ids of the thread it answers in, the one
///   answered last.
/// - `headers("X-Tag" = "{tag}")` — each other header, by its name.
/// - `secrets(token)` — the fields holding a `Secret` the text or the unsubscribe
///   link reveals.
///
/// Each but `secrets` is a format string over the struct's fields, written by name
/// (`{name}`, `{total:.2}`, `{{` for a brace), each field implementing `Display`. A
/// field none of them writes is attached: a `MailAttachment`, or an `Option` or a
/// `Vec` of them.
///
/// A placeholder naming no field is a compile error, and so is a control character
/// among the words a key writes itself, a NUL alone among `text`'s: no mail holds
/// either. A header the mail writes itself is refused too. The struct's name is stored
/// with each mail, and holds 1 to 128 letters, digits and `_`.
///
/// The struct is re-emitted unchanged, implements `Mail`, and gains
/// `to(&self, address)`: `Result<MailMessage, MailError>`.
#[proc_macro_attribute]
pub fn mail(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(mail::mail(args.into(), input.into())).into()
}
