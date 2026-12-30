//! The `#[mail]` decorator, re-exported by `nest-rs-mail` and reached through
//! the umbrella as `nest_rs::mail::mail`.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use proc_macro::TokenStream;

mod mail;
mod placeholder;
mod template;

/// Declares a mail: a struct with named fields, or a unit struct, whose fields
/// are the values it writes and the files it carries.
///
/// Keys, one of `html` and `text` at least:
///
/// - `subject = "Order {number} has shipped"` — required.
/// - `html` — its HTML, written in a template beside the file declaring it:
///   `OrderShippedMail` is in `order_shipped.html`.
/// - `text = "Hello {name}…"` — its plain text. Beside `html`, it is sent in place of the
///   text read off the HTML.
/// - `unsubscribe = "{link}"` — the `https` link its reader leaves a list by, in one
///   click (RFC 8058).
/// - `in_reply_to = "{thread}"` — the message ids of the thread it answers in, the one
///   answered last.
/// - `headers("X-Tag" = "{tag}")` — each other header, by its name.
/// - `secrets(token)` — the fields holding a `Secret` the HTML, the text or the
///   unsubscribe link reveals.
///
/// Each but `html` and `secrets`, and `subject` and `text` written as a `t!`, is a format
/// string over the struct's fields, written by name (`{name}`, `{total:.2}`, `{{` for a
/// brace), each field implementing `Display`. A field neither they nor the template read is
/// attached: a `MailAttachment`, or an `Option` or a `Vec` of them.
///
/// A placeholder naming no field is a compile error, and so is a control character
/// among the words a key writes itself, a NUL alone among `text`'s: no mail holds
/// either. A header the mail writes itself is refused too. The struct's name is stored
/// with each mail, and holds 1 to 128 letters, digits and `_`.
///
/// The struct is re-emitted unchanged, implements `Mail`, and gains
/// `to(&self, address)`: `Result<MailMessage, MailError>`.
///
/// # The template
///
/// HTML, read as the mail is compiled, in which
///
/// - `{{ name }}` and `{{ user.name }}` write a field as its `Display` does, `{{ total:.2 }}`
///   with two digits after its point;
/// - `{{ body|safe }}` writes HTML the app made, the one value written as it stands;
/// - `{% if note %}…{% elif count > 1 %}…{% else %}…{% endif %}` asks a `bool`, whether an
///   `Option`, a text or a list holds something, or how two values compare, a whole number
///   with a number of any type, under `not`, `and` and `or`. Inside it, `{{ note }}` is what the `Option` holds;
/// - `{% for post in posts %}…{% else %}…{% endfor %}` goes over a `Vec`, a slice or an
///   array, `loop.index`, `loop.first` and `loop.last` saying where a row stands;
/// - `{% include "footer.html" %}` stands for another template, beside this one or in
///   `src/mails/`;
/// - `{# a note #}` is not sent.
///
/// A value stands among an element's words, or between the quotes of an attribute saying
/// one thing, and whatever it holds is words there. An address opens with `https://`,
/// `http://`, `mailto:` or `tel:`, or with a value saying one whole; any other value inside
/// it is one part of it, percent-encoded. An address of another scheme is refused, when
/// the template is compiled or the mail made.
///
/// Each element is closed where it was opened. A script is refused, and so are the element
/// and the style a large mail client drops, and a field the mail has not: a refusal names
/// the line and the column of the template, and all of them are said at once.
///
/// # Its styles
///
/// A template stands in the framework's layout, whose classes are `button`, `panel`,
/// `table`, `small` and `preheader`, the words a mailbox shows after the subject. Its own
/// `<style>` names an element, a class, an id, or what stands in one, `.total td`. Each
/// style is written on the elements it names, since some clients drop a `<style>`: only
/// `@media`, `:hover` and the like stay in the mail's head, where they win over the rest. An
/// `align` a cell says itself stands over the sheet.
///
/// An app's own `src/mails/layout.html` stands in place of the framework's, `{{ content }}`
/// where each mail goes. Its `:root { --brand: #7c3aed; }` is the color of buttons and
/// links; `var(--accent, red)` reads a variable no `:root` may give.
///
/// Outlook for Windows, which pads cells alone, reads a table of one cell around a padded
/// `<div>` and spaces around a padded link's words, in comments no other client reads.
///
/// A template opening with `<!doctype html>` is a page of its own, written by another tool:
/// nothing stands around it, and its styles stay where they are. `<!doctype html>{{ page|safe }}`
/// is one the app holds whole as it sends: `page`, given without its own doctype, leaves as it
/// stands, and none of its HTML is checked.
///
/// # In several languages
///
/// `subject = t!("mails.welcome", name)` says a sentence of the crate's `locales/`, over the
/// mail's fields, and so does `text`. The field `locale` says which language its reader reads, the
/// tag their account holds, a `&str` or a `String`, or a `Locale`: the subject, the page, each
/// number and each date are in it, whatever its sender reads. An `Option` holding none, and a
/// tag the app does not speak, read the app's default.
///
/// The mail has a page in each language its subject is said in and in no other,
/// `welcome.en.html` and `welcome.fr.html`; a variant, `fr-CA`, reads its language's where it
/// has none. A page's layout and what it includes are read in its language where they are
/// written in it, `layout.fr.html`.
///
/// # Its images
///
/// `<img src="logo.png" alt="Acme" width="36">` shows an image beside the template or in
/// `src/mails/`, and `<img src="{{ code }}" …>` the one a field holds, a `MailAttachment`: the
/// mail carries it, apart from its files. Each is a PNG, a JPEG or a GIF, which every client
/// shows, and says its `alt` and its `width`. An address, `https://` first, is fetched by the
/// reader's client, where it is let to.
#[proc_macro_attribute]
pub fn mail(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(mail::mail(args.into(), input.into())).into()
}
