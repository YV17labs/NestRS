//! The language a mail is written in: its reader's, whatever its sender's.

use nest_rs_core::__private::{Locale, current_locale, default_locale, in_locale, said_in};

/// What the field `locale` of a mail says its reader reads.
#[diagnostic::on_unimplemented(
    message = "`{Self}` says no language of the app's",
    note = "the field `locale` of a mail said in several languages is a `Locale`, or an `Option` of \
            one whose `None` is the app's default"
)]
pub trait MailLocale {
    /// The language.
    fn locale(&self) -> Locale;
}

impl MailLocale for Locale {
    fn locale(&self) -> Locale {
        *self
    }
}

impl MailLocale for Option<Locale> {
    fn locale(&self) -> Locale {
        self.unwrap_or_else(default_locale)
    }
}

/// Run `write` in the language `reader` reads.
pub fn read_in<T>(reader: &impl MailLocale, write: impl FnOnce() -> T) -> T {
    in_locale(reader.locale(), write)
}

/// The place in `written`, the languages a mail has a page in, of the one being spoken.
pub fn page_in(written: &[&str]) -> usize {
    said_in(current_locale(), written.iter().copied())
}
