//! The rule a mail's name follows, read at compile time; a copy of the one
//! `nest-rs-mail` checks every mail by, pinned against it by a test there.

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
}
