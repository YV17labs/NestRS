//! [`Locale`], the language a unit of work speaks: ambient like any value a
//! unit carries, and only ever one of the app's own.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::ambient::{AmbientValue, Continuation, Entries, Entry};
use crate::request_scope;

/// What an app speaks before any boot said: the language the framework's own
/// sentences are written in.
const ENGLISH: Locale = Locale("en");

/// The longest language tag read: twice what RFC 5646 §4.4.1 asks a reader to take.
const LONGEST_TAG: usize = 70;

/// One of the languages the app speaks, as BCP 47 writes it: `fr`, `pt-BR`.
///
/// Read off a text through [`matching`](Self::matching), or off a payload, so a
/// language the app does not speak is never held, stored or said.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Locale(&'static str);

impl Locale {
    /// The app's language `tag` asks for: the tag itself, whatever its case, then
    /// each wider one (`pt-BR` reads `pt`), then any of the same language (`pt`
    /// reads `pt-BR`). `None` where the app speaks none of them.
    pub fn matching(tag: &str) -> Option<Self> {
        SPOKEN.read().matching(tag)
    }

    /// The tag, `fr` or `pt-BR`.
    pub fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl Serialize for Locale {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

/// A string on the wire, which a schema names no language of: the app's are read once it
/// boots.
impl schemars::JsonSchema for Locale {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "Locale".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "A language tag, as BCP 47 writes it.",
        })
    }
}

/// Reads a tag as [`Locale::matching`] does; the refusal lists the app's
/// languages, never what was written.
impl<'de> Deserialize<'de> for Locale {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Tag;

        impl de::Visitor<'_> for Tag {
            type Value = Locale;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a language this app speaks, {}", SPOKEN.read().listed())
            }

            fn visit_str<E: de::Error>(self, tag: &str) -> Result<Locale, E> {
                Locale::matching(tag)
                    .ok_or_else(|| E::custom(format_args!("not {}", &self as &dyn de::Expected)))
            }
        }

        deserializer.deserialize_str(Tag)
    }
}

/// Crosses every continuation, an answer included: the reader is the same person.
impl AmbientValue for Locale {
    fn carry(self: Arc<Self>, _into: Continuation) -> Option<Arc<Self>> {
        Some(self)
    }
}

/// The language the unit read, which its answer then depends on: held by the edge that
/// says so on the answer.
#[derive(Clone, Default)]
pub struct LocaleRead(Arc<Mutex<Option<Locale>>>);

impl LocaleRead {
    /// The last language [`current_locale`] answered under this mark: the one the answer
    /// is written in, where a layer changed it on the way.
    pub fn last(&self) -> Option<Locale> {
        *self.0.lock()
    }
}

/// Crosses into the work the answer waits on, and nothing that outlives it.
impl AmbientValue for LocaleRead {
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        (into == Continuation::Batch).then_some(self)
    }
}

/// What each language says for a sentence of the framework's, by its English text.
pub type Wordings = BTreeMap<&'static str, BTreeMap<&'static str, &'static str>>;

/// What the running app speaks.
struct Spoken {
    languages: Cow<'static, [&'static str]>,
    default: Locale,
    wordings: Wordings,
}

/// One per process, as one app runs in it: the last boot's.
static SPOKEN: RwLock<Spoken> = RwLock::new(Spoken {
    languages: Cow::Borrowed(&[ENGLISH.0]),
    default: ENGLISH,
    wordings: Wordings::new(),
});

impl Spoken {
    fn matching(&self, tag: &str) -> Option<Locale> {
        if tag.is_empty() || tag.len() > LONGEST_TAG {
            return None;
        }
        // OpenID Connect Core §5.1: some issuers write the separator `_`.
        let same = |written: &str, asked: &str| {
            written.len() == asked.len()
                && written
                    .bytes()
                    .zip(asked.bytes())
                    .all(|(w, a)| w.eq_ignore_ascii_case(&a) || (w == b'-' && a == b'_'))
        };
        let exactly = |asked: &str| self.languages.iter().find(|spoken| same(spoken, asked));
        let mut asked = tag;
        loop {
            if let Some(spoken) = exactly(asked) {
                return Some(Locale(spoken));
            }
            match asked.rfind(['-', '_']) {
                Some(at) => asked = &asked[..at],
                None => break,
            }
        }
        self.languages
            .iter()
            .find(|spoken| same(spoken.split('-').next().unwrap_or(spoken), asked))
            .map(|spoken| Locale(spoken))
    }

    /// The languages, as a refusal lists them.
    fn listed(&self) -> String {
        let languages: Vec<String> = self.languages.iter().map(|l| format!("`{l}`")).collect();
        languages.join(", ")
    }
}

/// The app speaks `languages`, and `default`, one of them, to whom asks for none;
/// `wordings` says the framework's own sentences in them.
pub fn speak(languages: Vec<&'static str>, default: &'static str, wordings: Wordings) {
    *SPOKEN.write() = Spoken {
        languages: languages.into(),
        default: Locale(default),
        wordings,
    };
}

/// `english` in the reader's language, where a language holds it: one no language does is
/// the app's own, whose answer depends on no reader.
pub(crate) fn worded(english: &str) -> Option<&'static str> {
    if !SPOKEN.read().wordings.contains_key(english) {
        return None;
    }
    // Reads the same lock, which a boot waiting to write would close to a second reader.
    let reader = current_locale();
    let spoken = SPOKEN.read();
    let said = spoken.wordings.get(english)?;
    widening(reader.0).find_map(|tag| said.get(tag).copied())
}

/// The language `tag`, whether or not a booted app speaks it: a test's own.
pub fn unmatched_locale(tag: &str) -> Locale {
    Locale(String::from(tag).leak())
}

/// The language the running unit speaks: its reader's, or the app's default.
///
/// An HTTP answer built after it was read says so, in `Content-Language` and
/// `Vary`.
pub fn current_locale() -> Locale {
    request_scope::current_request_ctx(|ctx| {
        let locale = ctx.ambient.read(|locale: &Locale| *locale);
        let locale = locale.unwrap_or_else(default_locale);
        ctx.ambient
            .read(|read: &LocaleRead| *read.0.lock() = Some(locale));
        locale
    })
    .unwrap_or_else(default_locale)
}

/// The language the running unit was given, unread, or `None` where it was given none.
pub fn spoken_locale() -> Option<Locale> {
    request_scope::current_request_ctx(|ctx| ctx.ambient.read(|locale: &Locale| *locale)).flatten()
}

/// The language the app speaks to whom asks for none.
pub fn default_locale() -> Locale {
    SPOKEN.read().default
}

/// `tag`, then each wider one: `zh-Hant-TW`, `zh-Hant`, `zh`.
pub fn widening(tag: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(tag), |tag| Some(tag.rsplit_once('-')?.0))
}

/// The place in `languages` of the one `locale` reads: its own, then each wider one. One
/// they lack altogether, which no boot lets an app speak, reads the app's default, then
/// the first.
pub fn said_in<'a>(locale: Locale, languages: impl Iterator<Item = &'a str> + Clone) -> usize {
    let find = |locale: Locale| {
        widening(locale.0).find_map(|tag| languages.clone().position(|language| language == tag))
    };
    find(locale)
        .or_else(|| find(default_locale()))
        .unwrap_or_default()
}

/// Run `f` speaking `locale`: what reads the language there leaves no mark on the
/// running unit, whose answer does not depend on its own.
pub fn in_locale<T>(locale: Locale, f: impl FnOnce() -> T) -> T {
    let mut added = Entries::default();
    added.set(Entry::of(Arc::new(locale)));
    added.set(Entry::of(Arc::new(LocaleRead::default())));
    request_scope::enter(added, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request_scope::RequestContinuation;
    use crate::{Correlation, with_ambient, with_request_scope};

    fn speaking(languages: &[&'static str]) -> Spoken {
        Spoken {
            languages: languages.to_vec().into(),
            default: Locale(languages[0]),
            wordings: Wordings::new(),
        }
    }

    #[test]
    fn a_tag_reads_itself_then_each_wider_one_then_a_variant_of_its_language() {
        let app = speaking(&["en", "fr", "fr-CA", "pt-BR", "zh-Hant"]);
        for (asked, spoken) in [
            ("fr", "fr"),
            ("FR-ca", "fr-CA"),
            ("fr_CA", "fr-CA"),
            ("fr-BE", "fr"),
            ("fr-CA-x-private", "fr-CA"),
            ("pt", "pt-BR"),
            ("pt-PT", "pt-BR"),
            ("zh-Hant-TW", "zh-Hant"),
        ] {
            assert_eq!(app.matching(asked), Some(Locale(spoken)), "{asked}");
        }
        for unspoken in ["de", "f", "fra", "", "-", "*", "fr CA", "é"] {
            assert_eq!(app.matching(unspoken), None, "{unspoken}");
        }
        let endless = "fr-".repeat(40);
        assert_eq!(
            app.matching(&endless),
            None,
            "no language is named at length"
        );
    }

    #[test]
    fn a_payload_naming_no_language_of_the_app_is_told_which_it_speaks_and_never_what_it_wrote() {
        speak(vec!["en", "fr"], "en", Wordings::new());
        let read = serde_json::from_str::<Locale>("\"fr-BE\"").unwrap();
        assert_eq!(read, Locale("fr"));
        assert_eq!(serde_json::to_string(&read).unwrap(), "\"fr\"");

        for written in ["\"klingon-secret\"", "[\"klingon-secret\"]"] {
            let refused = serde_json::from_str::<Locale>(written)
                .unwrap_err()
                .to_string();
            assert!(
                refused.contains("a language this app speaks, `en`, `fr`"),
                "{refused}"
            );
            assert!(!refused.contains("klingon"), "{refused}");
        }
    }

    #[test]
    fn a_unit_given_no_language_speaks_the_apps_default() {
        assert_eq!(current_locale().as_str(), "en", "before any boot");
        speak(vec!["de", "fr"], "de", Wordings::new());
        assert_eq!(current_locale().as_str(), "de");
        assert_eq!(spoken_locale(), None);
    }

    #[tokio::test]
    async fn the_language_crosses_every_continuation() {
        for into in [
            Continuation::Body,
            Continuation::Batch,
            Continuation::Task,
            Continuation::Commit,
            Continuation::Connection,
            Continuation::Envelope,
            Continuation::Answer,
        ] {
            let carried = with_request_scope(None, Correlation::minted(None), async {
                with_ambient(Arc::new(Locale("fr")), async {
                    RequestContinuation::capture(into)
                })
                .await
            })
            .await
            .expect("a unit is running where it was captured");
            assert_eq!(carried.enter(current_locale), Locale("fr"), "{into:?}");
        }
    }

    #[tokio::test]
    async fn reading_the_language_marks_the_unit_and_asking_which_was_given_does_not() {
        let read = LocaleRead::default();
        with_ambient(Arc::new(read.clone()), async {
            assert_eq!(spoken_locale(), None);
            assert_eq!(read.last(), None);
            current_locale();
            assert_eq!(read.last(), Some(Locale("en")), "the default answered");
            with_ambient(Arc::new(Locale("fr")), async { current_locale() }).await;
        })
        .await;
        assert_eq!(read.last(), Some(Locale("fr")), "a layer named another");
    }

    #[tokio::test]
    async fn speaking_another_language_inside_a_unit_marks_nothing_and_ends_with_it() {
        let read = LocaleRead::default();
        with_ambient(Arc::new(read.clone()), async {
            with_ambient(Arc::new(Locale("fr")), async {
                assert_eq!(in_locale(Locale("de"), current_locale), Locale("de"));
                assert_eq!(read.last(), None);
                assert_eq!(current_locale(), Locale("fr"));
            })
            .await;
        })
        .await;
        assert_eq!(
            in_locale(Locale("de"), current_locale),
            Locale("de"),
            "outside every unit"
        );
    }

    #[test]
    fn a_tests_own_language_needs_no_boot() {
        assert_eq!(unmatched_locale("pl").to_string(), "pl");
    }
}
