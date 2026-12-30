use nest_rs_core::__private::{Locale, unmatched_locale};

/// The language `tag`, written as BCP 47 writes it, whether or not a booted app speaks it:
/// what a test of one sentence gives a call's `locale`.
///
/// An app reads one with `Locale::matching`, which answers its own languages alone.
///
/// ```
/// assert_eq!(nest_rs_testing::locale("fr-CA").as_str(), "fr-CA");
/// ```
pub fn locale(tag: &str) -> Locale {
    unmatched_locale(tag)
}
