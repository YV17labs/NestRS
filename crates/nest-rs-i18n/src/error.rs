//! [`I18nError`] — why an app's languages do not boot.

use nest_rs_config::var_name;

/// Why an app's languages refuse the boot.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum I18nError {
    /// A crate says nothing in a language another one speaks.
    #[error(
        "`{krate}` says nothing in `{language}`, which `{speaker}` speaks: write its \
         `locales/{language}.toml`"
    )]
    UnspokenLanguage {
        /// The crate lacking the language.
        krate: &'static str,
        /// The language it lacks.
        language: &'static str,
        /// A crate speaking it.
        speaker: &'static str,
    },
    /// The app speaks several languages, and none is said to be the default.
    #[error(
        "the app speaks {}, and none is its default: set {} to one of them",
        listed(languages),
        var_name("i18n", "DEFAULT_LOCALE")
    )]
    NoDefault {
        /// The languages it speaks.
        languages: Vec<&'static str>,
    },
    /// The default language is none the app speaks.
    #[error(
        "{} names a language the app does not speak: it speaks {}",
        var_name("i18n", "DEFAULT_LOCALE"),
        listed(languages)
    )]
    UnspokenDefault {
        /// The languages it speaks.
        languages: Vec<&'static str>,
    },
    /// Two crates word the framework's sentences in one language.
    #[error(
        "`{first}` and `{second}` both word the framework's sentences in `{language}`: keep one \
         `[nest_rs]` for it"
    )]
    ContestedWording {
        /// The language they both word.
        language: &'static str,
        /// A crate wording it.
        first: &'static str,
        /// Another.
        second: &'static str,
    },
}

fn listed(languages: &[&str]) -> String {
    let languages: Vec<String> = languages
        .iter()
        .map(|language| format!("`{language}`"))
        .collect();
    languages.join(", ")
}
