//! The framework's own sentences in the app's languages, each held under its English
//! text: this crate's wording, then the app's own over it.

use std::collections::{BTreeMap, BTreeSet};

use nest_rs_core::__private::{Wordings, sentences, widening};

use crate::error::I18nError;
use crate::languages::ENGLISH;

/// Sentences of the framework's: a language, an English text and what it says there.
pub type Worded = &'static [(&'static str, &'static str, &'static str)];

/// What this crate's own `locales/` holds.
const SHIPPED: Worded = nest_rs_i18n_macros::shipped!();

/// What is shipped, then what each of the app's crates says over it.
pub(crate) fn wordings(
    worded: &BTreeMap<&'static str, Worded>,
    languages: &[&'static str],
) -> Result<Wordings, I18nError> {
    if let Some((language, [first, second])) = contested(worded) {
        return Err(I18nError::ContestedWording {
            language,
            first,
            second,
        });
    }
    let mut wordings = Wordings::new();
    let app = worded.values().copied().flatten();
    for (language, english, said) in SHIPPED.iter().chain(app) {
        wordings.entry(english).or_default().insert(language, said);
    }
    warn(&wordings, languages);
    Ok(wordings)
}

/// A language two crates word, whose reader would be told either's at the linker's
/// choice.
fn contested(worded: &BTreeMap<&'static str, Worded>) -> Option<(&'static str, [&'static str; 2])> {
    let mut wording: BTreeMap<&str, &str> = BTreeMap::new();
    for (krate, sentences) in worded {
        let languages: BTreeSet<&str> = sentences.iter().map(|(language, ..)| *language).collect();
        for language in languages {
            if let Some(first) = wording.insert(language, krate) {
                return Some((language, [first, krate]));
            }
        }
    }
    None
}

/// Says once what an operator would otherwise read off a client's answer: how many of
/// the framework's sentences each language leaves in English, and what a file words that
/// the framework does not say.
fn warn(wordings: &Wordings, languages: &[&'static str]) {
    let left = |language: &str| {
        let said = |english: &&str| {
            let Some(said) = wordings.get(english) else {
                return false;
            };
            widening(language).any(|tag| said.contains_key(tag))
        };
        sentences().filter(|english| !said(english)).count()
    };
    let foreign = languages
        .iter()
        .filter(|language| widening(language).last() != Some(ENGLISH));
    let in_english: Vec<String> = foreign
        .map(|language| (language, left(language)))
        .filter(|(_, left)| *left > 0)
        .map(|(language, left)| format!("`{language}` {left}"))
        .collect();
    let ours: BTreeSet<&str> = sentences().collect();
    let unknown: Vec<String> = wordings
        .keys()
        .filter(|english| !ours.contains(*english))
        .map(|english| format!("`{english}`"))
        .collect();
    if in_english.is_empty() && unknown.is_empty() {
        return;
    }
    let listed = |named: &[String]| (!named.is_empty()).then(|| named.join(", "));
    tracing::warn!(
        target: crate::TARGET,
        in_english = listed(&in_english),
        unknown = listed(&unknown),
        hint = "section `[nest_rs]` of a language's file holds the framework's sentences, each under its English text",
        "the framework's sentences are not all said in the app's languages",
    );
}

#[cfg(test)]
mod tests {
    use nest_rs_core::__private::{in_locale, said, speak, unmatched_locale};

    use super::*;

    #[test]
    fn a_shipped_language_says_every_sentence_of_the_frameworks_and_no_other() {
        let written: BTreeSet<&str> = sentences().collect();
        let shipped = SHIPPED.iter().filter(|(language, ..)| *language == "fr");
        let shipped: BTreeSet<&str> = shipped.map(|(_, english, _)| *english).collect();
        assert_eq!(shipped, written);
    }

    #[test]
    fn an_apps_wording_wins_over_what_is_shipped_and_the_rest_stays() {
        let worded: Worded = &[
            ("fr", "not found", "rien ici"),
            ("fr-CA", "conflict", "chicane"),
            ("pl", "not found", "nie znaleziono"),
        ];
        let languages = ["en", "fr", "fr-CA", "pl"];
        let wordings = wordings(&BTreeMap::from([("features", worded)]), &languages).unwrap();
        speak(languages.to_vec(), vec![], "en", wordings);
        for (tag, english, expected) in [
            ("fr", "not found", "rien ici"),
            ("fr-CA", "not found", "rien ici"),
            ("fr", "forbidden", "accès refusé"),
            ("fr-CA", "conflict", "chicane"),
            ("pl", "not found", "nie znaleziono"),
            ("pl", "forbidden", "forbidden"),
            ("en", "not found", "not found"),
            ("fr", "already taken", "already taken"),
        ] {
            let found = in_locale(unmatched_locale(tag), || said(english));
            assert_eq!(found, expected, "{tag}: {english}");
        }
    }

    #[test]
    fn two_crates_wording_one_language_are_refused() {
        let worded: Worded = &[("fr", "not found", "rien ici")];
        let other: Worded = &[("pl", "conflict", "konflikt"), ("fr", "gone", "parti")];
        let refused = wordings(
            &BTreeMap::from([("audio", worded), ("features", other)]),
            &["fr", "pl"],
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "`audio` and `features` both word the framework's sentences in `fr`: keep one \
             `[nest_rs]` for it"
        );
    }
}
