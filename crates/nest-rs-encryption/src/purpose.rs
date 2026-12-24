//! [`Purpose`] — what a derived key is for, declared once by
//! [`purpose!`](macro@crate::purpose).

use std::collections::BTreeMap;
use std::fmt;

use nest_rs_core::inventory;

/// What a value is encrypted or hashed for: each purpose has keys of its own, so
/// what one protects is read under no other. Made by
/// [`purpose!`](macro@crate::purpose) alone, once, as a `const`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Purpose(pub(crate) &'static str);

impl fmt::Display for Purpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Declare a [`Purpose`], named `<owner>:<what>` in lowercase letters, digits
/// and `_`:
///
/// ```
/// use nest_rs_encryption::{Purpose, purpose};
///
/// const IBAN: Purpose = purpose!("accounts:iban");
/// assert_eq!(IBAN.to_string(), "accounts:iban");
/// ```
///
/// The owner is the feature storing the value in an app, the crate in a
/// community package (`nestrs_vault:secret`), and `nestrs` the framework's. A
/// name off that form does not compile:
///
/// ```compile_fail
/// const IBAN: nest_rs_encryption::Purpose = nest_rs_encryption::purpose!("iban");
/// ```
///
/// One declared at two places fails the boot of an app reading the keys, naming
/// both. Nothing encrypted under a purpose is read once its name changes.
#[macro_export]
macro_rules! purpose {
    ($name:literal) => {{
        const __PURPOSE: $crate::Purpose = $crate::__private::declare($name);
        $crate::__private::inventory::submit! {
            $crate::__private::Declared {
                purpose: __PURPOSE,
                at: ::core::concat!(::core::file!(), ":", ::core::line!()),
            }
        }
        __PURPOSE
    }};
}

/// One `purpose!` a binary links.
pub struct Declared {
    /// What it declares.
    pub purpose: Purpose,
    /// The file and the line it stands at.
    pub at: &'static str,
}

inventory::collect!(Declared);

const FORM: &str = "a purpose reads `<owner>:<what>`, in lowercase letters, digits and `_`, such \
                    as `accounts:iban`";

/// The purpose `name` spells. Evaluated in a `const` by `purpose!`.
#[expect(
    clippy::panic,
    reason = "only ever evaluated in a const, where a panic is the compile error naming the form"
)]
pub const fn declare(name: &'static str) -> Purpose {
    let bytes = name.as_bytes();
    let (mut at, mut words, mut empty) = (0, 1, true);
    while at < bytes.len() {
        match bytes[at] {
            b'a'..=b'z' | b'0'..=b'9' | b'_' => empty = false,
            b':' if !empty => {
                words += 1;
                empty = true;
            }
            _ => panic!("{}", FORM),
        }
        at += 1;
    }
    if words < 2 || empty {
        panic!("{}", FORM);
    }
    Purpose(name)
}

/// Refuse one purpose declared at two places of this binary.
pub(crate) fn refuse_shared() -> anyhow::Result<()> {
    shared(inventory::iter::<Declared>())
}

/// The refusal of one name at two places among `declared`. One place met twice is
/// one declaration: a unit-test binary links its crate twice.
fn shared<'a>(declared: impl IntoIterator<Item = &'a Declared>) -> anyhow::Result<()> {
    let mut places = BTreeMap::new();
    for Declared { purpose, at } in declared {
        let first = *places.entry(purpose.0).or_insert(*at);
        if first != *at {
            anyhow::bail!(
                "the purpose `{purpose}` is declared at {first} and at {at}: each would read what \
                 the other encrypted — declare it once, as a `const` both name, or give each a \
                 name of its own"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(name: &'static str, at: &'static str) -> Declared {
        Declared {
            purpose: declare(name),
            at,
        }
    }

    #[test]
    fn a_purpose_is_two_or_more_words_in_lowercase() {
        for name in ["accounts:iban", "nestrs:queue:payload", "nestrs_vault:v2"] {
            assert_eq!(declare(name).to_string(), name);
        }
        for name in [
            "",
            "iban",
            "Accounts:iban",
            "accounts:",
            ":iban",
            "accounts::iban",
            "accounts:i ban",
            "accounts-eu:iban",
        ] {
            let refused = std::panic::catch_unwind(|| declare(name)).expect_err(name);
            assert_eq!(
                refused.downcast_ref::<String>().map(String::as_str),
                Some(FORM)
            );
        }
    }

    #[test]
    fn one_purpose_at_two_places_is_refused_naming_both_and_one_place_met_twice_is_not() {
        let once = declared("accounts:iban", "src/a.rs:3");
        let other = declared("accounts:card", "src/a.rs:4");
        shared([&once, &other, &once]).expect("one declaration each");

        let again = declared("accounts:iban", "src/b.rs:9");
        let refused = shared([&once, &other, &again])
            .expect_err("two places")
            .to_string();
        for named in ["`accounts:iban`", "src/a.rs:3", "src/b.rs:9"] {
            assert!(refused.contains(named), "{refused}");
        }
    }
}
