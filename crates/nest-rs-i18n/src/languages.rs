//! The languages an app speaks: those of the crates whose modules it imports.

use std::any::TypeId;
use std::collections::BTreeMap;

use nest_rs_config::ConfigModule;
use nest_rs_core::__private::{OtherNames, speak, widening};
use nest_rs_core::{Composition, Container, anyhow};

use crate::config::I18nConfig;
use crate::error::I18nError;
use crate::wording::{Worded, wordings};

/// What a module says of its crate's `locales/`, submitted by `#[module]`.
pub struct Locales {
    /// The module's type, whose reach decides whether the app speaks its languages.
    pub module: fn() -> TypeId,
    /// The crate holding the files.
    pub krate: &'static str,
    /// The languages of its files, sorted.
    pub languages: &'static [&'static str],
    /// What a client may call each otherwise, beside the tag it reads as.
    pub other_names: &'static [(&'static str, &'static str)],
    /// The framework's sentences its files word.
    pub worded: Worded,
}

nest_rs_core::inventory::collect!(Locales);

/// Each reached crate with its languages, by name.
type Speakers = BTreeMap<&'static str, &'static [&'static str]>;

/// Whether the binary links sentences in more than one language, which no app of it speaks
/// otherwise.
#[cfg(feature = "http")]
pub(crate) fn links_several() -> bool {
    let mut linked = nest_rs_core::inventory::iter::<Locales>().flat_map(|entry| entry.languages);
    let first = linked.next();
    linked.any(|language| Some(language) != first)
}

pub(crate) fn wire(container: &Container) -> anyhow::Result<()> {
    let config = ConfigModule::resolved::<I18nConfig>(container)?;
    let composition = container.get::<Composition>();
    let reached = |entry: &&Locales| {
        composition
            .as_ref()
            .is_some_and(|c| c.reaches((entry.module)()))
    };
    let crates = || nest_rs_core::inventory::iter::<Locales>().filter(reached);
    let speakers: Speakers = crates()
        .map(|entry| (entry.krate, entry.languages))
        .collect();
    let worded = crates().map(|entry| (entry.krate, entry.worded)).collect();
    let languages = spoken(&speakers)?;
    let default = default_of(&languages, config.default_locale.as_deref())?;
    let wordings = wordings(&worded, &languages)?;
    let mut other_names: OtherNames = crates()
        .flat_map(|entry| entry.other_names)
        .copied()
        .collect();
    other_names.sort_unstable();
    other_names.dedup();
    speak(languages, other_names, default, wordings);
    Ok(())
}

/// Every language a crate speaks, each held to be spoken by all of them.
fn spoken(speakers: &Speakers) -> Result<Vec<&'static str>, I18nError> {
    let mut spoken: Vec<&'static str> = speakers.values().copied().flatten().copied().collect();
    spoken.sort_unstable();
    spoken.dedup();
    for (krate, languages) in speakers {
        let says = |language: &str| widening(language).any(|wider| languages.contains(&wider));
        if let Some(language) = spoken.iter().find(|language| !says(language)) {
            let speaker = speakers
                .iter()
                .find(|(_, spoken)| spoken.contains(language));
            return Err(I18nError::UnspokenLanguage {
                krate,
                language,
                speaker: speaker.map_or("", |(krate, _)| krate),
            });
        }
    }
    if spoken.is_empty() {
        spoken.push(ENGLISH);
    }
    Ok(spoken)
}

pub(crate) const ENGLISH: &str = "en";

fn default_of(languages: &[&'static str], named: Option<&str>) -> Result<&'static str, I18nError> {
    let find = |tag: &str| languages.iter().copied().find(|language| *language == tag);
    match (named, languages) {
        (Some(named), _) => find(named).ok_or(I18nError::UnspokenDefault {
            languages: languages.to_vec(),
        }),
        (None, [only]) => Ok(only),
        (None, _) => find(ENGLISH).ok_or(I18nError::NoDefault {
            languages: languages.to_vec(),
        }),
    }
}

/// `tag` as ICU reads one; a test's own that is no tag is ICU's unknown language.
pub(crate) fn icu(tag: &str) -> icu_locale_core::Locale {
    icu_locale_core::Locale::try_from_str(tag).unwrap_or(icu_locale_core::Locale::UNKNOWN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_crate_speaks_what_another_does_or_a_wider_language() {
        let speakers = Speakers::from([
            ("audio", &["en", "fr"][..]),
            ("features", &["en", "fr", "fr-CA"]),
        ]);
        assert_eq!(spoken(&speakers).unwrap(), ["en", "fr", "fr-CA"]);

        let lacking = Speakers::from([("audio", &["en"][..]), ("features", &["en", "fr-CA"])]);
        assert_eq!(
            spoken(&lacking).unwrap_err().to_string(),
            "`audio` says nothing in `fr-CA`, which `features` speaks: write its \
             `locales/fr-CA.toml`"
        );
        assert_eq!(
            spoken(&Speakers::new()).unwrap(),
            ["en"],
            "an app saying nothing"
        );
    }

    #[test]
    fn the_default_is_the_one_named_then_english_then_the_only_one() {
        assert_eq!(default_of(&["en", "fr"], Some("fr")).unwrap(), "fr");
        assert_eq!(default_of(&["de", "en"], None).unwrap(), "en");
        assert_eq!(default_of(&["fr"], None).unwrap(), "fr");

        let variable = nest_rs_config::var_name("i18n", "DEFAULT_LOCALE");
        assert_eq!(
            default_of(&["de", "fr"], None).unwrap_err().to_string(),
            format!(
                "the app speaks `de`, `fr`, and none is its default: set {variable} to one of them"
            )
        );
        assert_eq!(
            default_of(&["de", "fr"], Some("pl"))
                .unwrap_err()
                .to_string(),
            format!("{variable} names a language the app does not speak: it speaks `de`, `fr`")
        );
    }
}
