//! The framework's own sentences in other languages, each held under its English text.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use nest_rs_core::__private::current_locale;

use crate::languages::widening;

/// Sentences of the framework's: a language, an English text and what it says there.
type Worded = &'static [(&'static str, &'static str, &'static str)];

/// What this crate's own `locales/` holds.
const SHIPPED: Worded = nest_rs_i18n_macros::shipped!();

/// What each language says, by English text.
type Wordings = HashMap<&'static str, Vec<(&'static str, &'static str)>>;

static WORDINGS: LazyLock<Wordings> = LazyLock::new(|| {
    let mut wordings = Wordings::new();
    for (language, english, said) in SHIPPED {
        wordings.entry(english).or_default().push((language, said));
    }
    wordings
});

/// `english` in the reader's language, where a language holds it: one no language does is
/// the app's own, whose answer depends on no reader.
pub(crate) fn say(english: &str) -> Option<Cow<'static, str>> {
    let wordings = WORDINGS.get(english)?;
    let said = widening(current_locale().as_str())
        .find_map(|tag| wordings.iter().find(|(language, _)| *language == tag));
    said.map(|(_, said)| Cow::Borrowed(*said))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use nest_rs_core::__private::{in_locale, sentences, unmatched_locale};

    use super::*;

    fn names(text: &str) -> BTreeSet<&str> {
        let named = text.split("%{").skip(1);
        named
            .filter_map(|after| Some(after.split_once('}')?.0))
            .collect()
    }

    #[test]
    fn a_shipped_language_says_every_sentence_of_the_frameworks_and_no_other() {
        let written: BTreeSet<&str> = sentences().collect();
        let shipped = SHIPPED.iter().filter(|(language, ..)| *language == "fr");
        assert_eq!(
            shipped
                .map(|(_, english, _)| *english)
                .collect::<BTreeSet<_>>(),
            written
        );
        for (language, english, said) in SHIPPED {
            assert_eq!(names(said), names(english), "{language}: {english}");
        }
    }

    #[test]
    fn a_sentence_is_said_in_a_language_or_a_wider_one_and_as_written_in_any_other() {
        let said = |tag| in_locale(unmatched_locale(tag), || say("not found"));
        assert_eq!(said("fr-CA").as_deref(), Some("introuvable"));
        assert_eq!(said("pl"), None);
    }
}
