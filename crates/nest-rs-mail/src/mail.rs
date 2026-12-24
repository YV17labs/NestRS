use std::fmt::{self, Arguments, Display};

use nest_rs_core::Secret;

use crate::MailError;

/// A mail declared by its type, as `#[mail]` implements it.
pub trait Mail {
    /// The type's name, which the queue stores, a log line says and a test finds
    /// a mail by.
    const NAME: &'static str;
}

/// A value a mail writes: anything `Display` writes.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be written in a mail",
    note = "a field a mail writes implements `Display`; one holding a `Secret` is named in the \
            attribute, `secrets(field)`, and a `MailAttachment` is attached by its field alone, \
            which no key writes"
)]
pub trait MailText: Display {}

#[diagnostic::do_not_recommend]
impl<T: Display + ?Sized> MailText for T {}

/// A value `secrets(…)` names: a `Secret` over what `Display` writes.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no `Secret`",
    note = "a field `secrets(…)` names holds a `nest_rs::core::Secret`"
)]
pub trait SecretMailText {
    /// What the secret holds.
    type Text: Display;

    /// The value itself, for the text that reveals it.
    fn text(&self) -> &Self::Text;
}

impl<T: Display> SecretMailText for Secret<T> {
    type Text = T;

    fn text(&self) -> &T {
        self.expose_secret()
    }
}

/// `value`, once its type is known to be one a mail writes.
pub fn shown<T: MailText + ?Sized>(value: &T) -> &T {
    value
}

/// What `secret` holds, once its type is known to be a `Secret`.
pub fn revealed<S: SecretMailText>(secret: &S) -> &S::Text {
    secret.text()
}

/// `part` as its literal writes it. A `Display` that fails is a refusal, where
/// `format!` would panic.
#[expect(
    clippy::map_err_ignore,
    reason = "a `fmt::Error` says nothing the refusal does not"
)]
pub fn written(part: &'static str, literal: Arguments<'_>) -> Result<String, MailError> {
    let mut written = String::new();
    fmt::write(&mut written, literal)
        .map_err(|_| MailError::invalid(part, "holds a value that could not be written"))?;
    Ok(written)
}
