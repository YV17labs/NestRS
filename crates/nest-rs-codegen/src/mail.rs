//! The rules a mail's declaration follows, read at compile time; copies of those
//! `nest-rs-mail` checks every mail by, pinned against them by a test there.

/// The longest a mail's name may be, in characters.
const MAX: usize = 128;

/// Whether `name`, the struct's own, is one a mail is stored under: 1 to `MAX`
/// letters, digits and `_`.
pub fn is_valid_mail_name(name: &str) -> bool {
    (1..=MAX).contains(&name.chars().count())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// The refusal of a `#[mail]` struct outside the rule: the runtime's sentence
/// with the site in front.
pub fn invalid_mail_name() -> String {
    format!(
        "{}: the mail's type is not named by 1 to {MAX} letters, digits and `_`",
        crate::args::site("mail", None),
    )
}

/// Whether `words`, those a subject writes itself, may stand in one: no control
/// character is among them.
pub fn is_valid_mail_subject(words: &str) -> bool {
    !words.contains(char::is_control)
}

/// The refusal of a subject's words outside the rule: the runtime's sentence with
/// the site in front.
pub fn invalid_mail_subject() -> String {
    format!(
        "{}: the mail's subject holds a control character",
        crate::args::site("mail", Some("subject")),
    )
}

/// Whether `words`, those a text writes itself, may stand in one: no NUL is among
/// them.
pub fn is_valid_mail_text(words: &str) -> bool {
    !words.contains('\0')
}

/// The refusal of a text's words outside the rule: the runtime's sentence with the
/// site in front.
pub fn invalid_mail_text() -> String {
    format!(
        "{}: the mail's text holds a NUL",
        crate::args::site("mail", Some("text")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_takes_letters_digits_and_an_underscore_up_to_the_length() {
        for taken in ["WelcomeMail", "Réinitialisation_2", "_"] {
            assert!(is_valid_mail_name(taken), "{taken:?}");
        }
        assert!(is_valid_mail_name(&"é".repeat(MAX)));
        for refused in ["", "Welcome Mail", "Order\u{b7}Mail"] {
            assert!(!is_valid_mail_name(refused), "{refused:?}");
        }
        assert!(!is_valid_mail_name(&"a".repeat(MAX + 1)));
    }

    #[test]
    fn a_subject_takes_no_control_character_and_a_text_no_nul() {
        assert!(is_valid_mail_subject("Réinitialisation: 2 / 3"));
        for refused in ["a\tb", "a\nb", "a\0b", "a\u{85}b"] {
            assert!(!is_valid_mail_subject(refused), "{refused:?}");
        }
        assert!(is_valid_mail_text("a\r\nb\tc"));
        assert!(!is_valid_mail_text("a\0b"));
    }
}
