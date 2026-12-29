//! Saying a sentence a `t!` holds: the text of a language, its plural form, its values.

use std::fmt::{self, Display};

use icu_plurals::{PluralCategory, PluralRules};
use nest_rs_core::__private::{Locale, current_locale, default_locale, in_locale};

use crate::formatted::write_number;
use crate::languages::{icu, widening};

/// What a sentence says in one language.
#[non_exhaustive]
pub enum Sentence {
    /// One text, whatever the number.
    Text(&'static str),
    /// A text by plural form.
    Forms(&'static [(&'static str, &'static str)]),
}

/// A whole number a counted sentence is said by.
#[diagnostic::on_unimplemented(
    message = "`count` takes a whole number, and `{Self}` is none",
    label = "this is no whole number",
    note = "a number with decimals is a value like another: name it otherwise, `total = …`"
)]
pub trait WholeNumber {
    /// The number.
    fn whole(&self) -> i128;
}

macro_rules! whole_number {
    ($($int:ty)*) => {$(
        impl WholeNumber for $int {
            fn whole(&self) -> i128 {
                (*self).into()
            }
        }
    )*};
}

whole_number!(i8 i16 i32 i64 i128 u8 u16 u32 u64);

impl WholeNumber for usize {
    fn whole(&self) -> i128 {
        *self as i128
    }
}

impl WholeNumber for isize {
    fn whole(&self) -> i128 {
        *self as i128
    }
}

impl<N: WholeNumber> WholeNumber for &N {
    fn whole(&self) -> i128 {
        (*self).whole()
    }
}

/// The values a sentence says, by name.
type Values<'a> = &'a [(&'a str, &'a dyn Display)];

/// The sentence of `texts` in `locale`, or the reader's language.
pub fn said(
    texts: &[(&'static str, &'static str)],
    locale: impl Into<Option<Locale>>,
) -> &'static str {
    in_language(texts, locale.into().unwrap_or_else(current_locale)).1
}

/// The same, saying `values`.
pub fn filled(
    texts: &[(&'static str, &'static str)],
    locale: impl Into<Option<Locale>>,
    values: Values<'_>,
) -> String {
    speaking(locale, |spoken| fill(in_language(texts, spoken).1, values))
}

/// The form of a counted sentence `count` takes, saying it and `values`.
pub fn counted(
    sentences: &[(&'static str, Sentence)],
    locale: impl Into<Option<Locale>>,
    count: i128,
    values: Values<'_>,
) -> String {
    speaking(locale, |spoken| {
        let (language, sentence) = in_language(sentences, spoken);
        let text = match sentence {
            Sentence::Text(text) => text,
            Sentence::Forms(forms) => form(language, forms, count),
        };
        let count = Count(count);
        let mut said: Vec<(&str, &dyn Display)> = vec![("count", &count)];
        said.extend(values);
        fill(text, &said)
    })
}

/// A counted sentence's number, in the digits of the language it is said in.
struct Count(i128);

impl Display for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_number(&self.0.into(), current_locale(), f)
    }
}

/// Run `f` in `locale`, which the values it prints then follow, or in the reader's
/// language.
fn speaking<T>(locale: impl Into<Option<Locale>>, f: impl FnOnce(Locale) -> T) -> T {
    match locale.into() {
        Some(locale) => in_locale(locale, || f(locale)),
        None => f(current_locale()),
    }
}

/// What a sentence says in `locale`, and in which language: its own, then each wider one.
/// A language the sentence lacks altogether, which no boot lets an app speak, is said in
/// the app's default.
fn in_language<'a, T>(said: &'a [(&'static str, T)], locale: Locale) -> &'a (&'static str, T) {
    let find = |locale: Locale| {
        widening(locale.as_str()).find_map(|tag| said.iter().find(|(language, _)| *language == tag))
    };
    let found = find(locale).or_else(|| find(default_locale()));
    match (found, said) {
        (Some(found), _) | (None, [found, ..]) => found,
        (None, []) => unreachable!("a `t!` compiles with a language or more"),
    }
}

fn form(language: &str, forms: &[(&'static str, &'static str)], count: i128) -> &'static str {
    let written = |name: &str| {
        forms
            .iter()
            .find(|(form, _)| *form == name)
            .map(|(_, text)| *text)
    };
    let exact = match count {
        0 => written("0"),
        1 => written("1"),
        _ => None,
    };
    exact
        .or_else(|| written(category(language, count)?))
        .or_else(|| written("other"))
        .unwrap_or_default()
}

/// The form CLDR gives `count` in `language`.
fn category(language: &str, count: i128) -> Option<&'static str> {
    let rules = PluralRules::try_new_cardinal((&icu(language)).into()).ok()?;
    Some(match rules.category_for(count) {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    })
}

pub(crate) fn fill(text: &str, values: Values<'_>) -> String {
    let (names, values): (Vec<&str>, Vec<String>) = values
        .iter()
        .map(|(name, value)| (*name, value.to_string()))
        .unzip();
    rust_i18n::replace_patterns(text, &names, &values)
}
