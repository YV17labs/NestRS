//! Saying a sentence a `t!` holds: the text of a language, its plural form, its values.

use std::fmt::Display;

use icu_plurals::{PluralCategory, PluralRules};
use nest_rs_core::__private::{Locale, current_locale, fill, in_locale, said_in};

use crate::formatted::number;
use crate::languages::icu;

/// A counted sentence's text by plural form, `other` alone where it is said one way.
type Forms = &'static [(&'static str, &'static str)];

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
    speaking(locale, |spoken| {
        filling(in_language(texts, spoken).1, values)
    })
}

/// The form of a counted sentence `count` takes, saying it and `values`.
pub fn counted(
    sentences: &[(&'static str, Forms)],
    locale: impl Into<Option<Locale>>,
    count: i128,
    values: Values<'_>,
) -> String {
    speaking(locale, |spoken| {
        let (language, forms) = in_language(sentences, spoken);
        let written = number(count);
        let mut said: Vec<(&str, &dyn Display)> = vec![("count", &written)];
        said.extend(values);
        filling(form(language, forms, count), &said)
    })
}

/// Run `f` in `locale`, which the values it prints then follow, or in the reader's
/// language.
fn speaking<T>(locale: impl Into<Option<Locale>>, f: impl FnOnce(Locale) -> T) -> T {
    match locale.into() {
        Some(locale) => in_locale(locale, || f(locale)),
        None => f(current_locale()),
    }
}

/// What a sentence says in `locale`, and in which language.
fn in_language<'a, T>(said: &'a [(&'static str, T)], locale: Locale) -> &'a (&'static str, T) {
    &said[said_in(locale, said.iter().map(|(language, _)| *language))]
}

fn form(language: &str, forms: Forms, count: i128) -> &'static str {
    let text = |found: &dyn Fn(&str) -> bool| {
        let form = forms.iter().find(|(form, _)| found(form));
        form.map(|(_, text)| *text)
    };
    let taken =
        |category| text(&|form| PluralCategory::get_for_cldr_string(form) == Some(category));
    text(&|form| form.parse() == Ok(count))
        .or_else(|| taken(category(language, count)?))
        .or_else(|| text(&|form| form == "other"))
        .unwrap_or_default()
}

/// The form CLDR gives `count` in `language`, and none below zero: it gives -1 the form of 1,
/// which a sentence may word "an item".
fn category(language: &str, count: i128) -> Option<PluralCategory> {
    if count < 0 {
        return None;
    }
    let rules = PluralRules::try_new_cardinal((&icu(language)).into()).ok()?;
    Some(rules.category_for(count))
}

fn filling(text: &str, values: Values<'_>) -> String {
    fill(text, |name| {
        let (_, value) = values.iter().find(|(given, _)| *given == name)?;
        Some(value.to_string().into())
    })
}
