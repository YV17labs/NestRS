//! `t!` in each shape: a text, one saying values, a counted one, and one naming its
//! language. This crate's `locales/` is also what a build without the feature ignores.

use nest_rs::i18n::{Locale, t};

pub fn greeting() -> &'static str {
    t!("hygiene.greeting")
}

pub fn renamed(from: &str, to: impl std::fmt::Display) -> String {
    t!("hygiene.renamed", from, to = to)
}

pub fn renames(count: u16, reader: Option<Locale>) -> String {
    t!(
        "hygiene.renames",
        count,
        to = t!("hygiene.greeting", locale = reader),
        locale = reader
    )
}
