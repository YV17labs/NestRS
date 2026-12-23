//! The rule a mail's name follows: the runtime's copy, pinned against the one
//! `#[mail]` checks a struct's name with, since the macro crate cannot depend on
//! this one.

use nest_rs_codegen::__private::{invalid_mail_name, is_valid_mail_name};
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
