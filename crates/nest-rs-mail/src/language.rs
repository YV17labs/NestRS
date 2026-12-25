//! The language a mail is read in, of those it is written in.

use crate::page::Condition;

/// What says which language a reader reads: a text, or an `Option` of one.
#[diagnostic::on_unimplemented(
    message = "`{Self}` says no language",
    note = "the field `language` of a mail written in several is a text, `fr` or `pt-BR`, or an \
            `Option` of one"
)]
pub trait MailLanguage {
    /// The language, where it says one.
    fn said(&self) -> Option<&str>;
}

#[diagnostic::do_not_recommend]
impl<T: Condition<Held: AsRef<str>> + ?Sized> MailLanguage for T {
    fn said(&self) -> Option<&str> {
        self.held().map(AsRef::as_ref)
    }
}

/// The place in `written` of the language a reader of `reader` reads: that one or the next
/// wider, `pt` for `pt-BR`, and the first where there is neither (RFC 4647, 3.4).
pub fn language<T: MailLanguage + ?Sized>(reader: &T, written: &[&str]) -> usize {
    let asked = reader.said().unwrap_or_default().replace('_', "-");
    let mut range = asked.as_str();
    loop {
        let is_asked = |tag: &&str| tag.eq_ignore_ascii_case(range);
        if let Some(at) = written.iter().position(is_asked) {
            return at;
        }
        let Some((wider, _)) = range.rsplit_once('-') else {
            return 0;
        };
        // One letter opens what follows it, and says nothing without.
        range = match wider.rsplit_once('-') {
            Some((wider, letter)) if letter.len() == 1 => wider,
            _ => wider,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_reads_their_language_the_next_wider_or_the_mail_s_own() {
        let written = ["en", "pt", "pt-BR", "zh-Hant"];
        for (asked, read) in [
            ("en", "en"),
            ("pt-BR", "pt-BR"),
            ("PT_br", "pt-BR"),
            ("pt-PT", "pt"),
            ("zh-Hant-TW", "zh-Hant"),
            ("zh-Hant-x-acme", "zh-Hant"),
            // No wider one is narrower: a reader of `zh` may not read this script.
            ("zh", "en"),
            ("de-CH", "en"),
            ("", "en"),
            ("-", "en"),
        ] {
            assert_eq!(written[language(asked, &written)], read, "{asked}");
        }
        assert_eq!(language(&None::<String>, &written), 0);
        assert_eq!(language(&Some("pt"), &written), 1);
    }
}
