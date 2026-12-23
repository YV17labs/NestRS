//! The rules a mail's declaration follows: the runtime's copies, pinned against
//! those `#[mail]` checks a struct's name, its subject and its text with, since the
//! macro crate cannot depend on this one.

use nest_rs_codegen::__private::{
    invalid_mail_name, invalid_mail_subject, invalid_mail_text, is_valid_mail_name,
    is_valid_mail_subject, is_valid_mail_text,
};
use nest_rs_mail::__private::{NAME_MAX, addressed};

#[test]
fn the_decorator_s_copy_of_the_name_rule_agrees_with_the_one_a_mail_is_read_by() {
    let longest = "é".repeat(NAME_MAX);
    let too_long = "a".repeat(NAME_MAX + 1);
    for name in [
        "WelcomeMail",
        "Réinitialisation_2",
        "_",
        longest.as_str(),
        "",
        "Welcome Mail",
        "a\nb",
        "a-b",
        "\u{938}\u{94d}\u{935}Mail",
        "Order\u{b7}Mail",
        too_long.as_str(),
    ] {
        let read = addressed(name, "ada@acme.test", String::new(), String::new());
        assert_eq!(is_valid_mail_name(name), read.is_ok(), "{name:?}");
        if let Err(refused) = read {
            let said = refused.to_string();
            assert_eq!(invalid_mail_name(), format!("#[mail]: {said}"), "{name:?}");
            assert!(said.contains(&format!("1 to {NAME_MAX}")), "{said}");
        }
    }
}

#[test]
fn the_decorator_s_copies_of_the_subject_and_text_rules_agree_with_those_a_mail_is_read_by() {
    let beyond = ['\u{200b}', '\u{2028}', '\u{2029}', '\u{feff}', '中'];
    for c in ('\0'..='\u{ff}').chain(beyond) {
        let words = format!("a{c}b");
        let read = |subject: &str, text: &str| {
            addressed("WelcomeMail", "ada@acme.test", subject.into(), text.into())
                .map_err(|refused| refused.to_string())
        };
        let subject = read(&words, "");
        assert_eq!(is_valid_mail_subject(&words), subject.is_ok(), "{words:?}");
        if let Err(said) = subject {
            assert_eq!(invalid_mail_subject(), format!("#[mail] `subject`: {said}"));
        }
        let text = read("", &words);
        assert_eq!(is_valid_mail_text(&words), text.is_ok(), "{words:?}");
        if let Err(said) = text {
            assert_eq!(invalid_mail_text(), format!("#[mail] `text`: {said}"));
        }
    }
}
