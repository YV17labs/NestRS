//! [`Locale`], the language a unit of work speaks: ambient like any value a
//! unit carries, and only ever one of the app's own.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::ambient::{AmbientValue, Continuation, Entries, Entry, Pending};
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
macro_rules! crosses_everywhere {
    ($($locale:ty),+) => {
        $(impl AmbientValue for $locale {
            fn carry(self: Arc<Self>, _into: Continuation) -> Option<Arc<Self>> {
                Some(self)
            }
        })+
    };
}

crosses_everywhere!(UriLocale, SavedLocale, AskedLocale, NamedLocale);

/// The language the request's own address names, `/fr/posts`: a layer attaches it, it wins
/// over every other, and the answer says it varies on nothing for it, since a cache keeps one
/// answer an address.
///
/// Never one read anywhere else, a cookie or a header: a cache would serve it to a reader of
/// another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UriLocale(pub Locale);

/// The language a reader saved, read off a cookie, an account or a header of the app's own: a
/// layer attaches it on every request, `None` for a reader who saved none, whose client's
/// language then stays. The last one attached decides.
///
/// Found or not, no cache serves the answer again, since a request like it may come from
/// somebody who saved another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SavedLocale(pub Option<Locale>);

/// The language a request asks for, spoken where nothing else names one.
#[derive(Clone, Copy)]
pub struct AskedLocale(pub Locale);

/// The language a call names for what it says alone, whatever its reader's.
#[derive(Clone, Copy)]
struct NamedLocale(Locale);

/// What decided a language, from what a cache tells by itself to what it never does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the edge answering matches every source, so one added fails its build rather than saying nothing to a cache"
)]
pub enum LocaleSource {
    /// The request's address, which a cache keys every answer by.
    #[default]
    Uri,
    /// The request's `Accept-Language`, or its absence.
    Header,
    /// What a reader saved, or their having saved none: no header names it to a cache.
    Saved,
}

/// A language, and what decided it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourcedLocale {
    /// The language.
    pub locale: Locale,
    /// What decided it.
    pub source: LocaleSource,
}

/// The languages the guards of a running stage attached, which are ambient once it passed.
#[derive(Clone, Copy, Debug)]
pub struct AttachedLocale {
    uri: Option<UriLocale>,
    saved: Option<SavedLocale>,
}

impl AttachedLocale {
    /// What `pending` holds.
    pub fn of(pending: &Pending) -> Option<Self> {
        let uri = pending.get::<UriLocale>().map(|uri| *uri);
        let saved = pending.get::<SavedLocale>().map(|saved| *saved);
        (uri.is_some() || saved.is_some()).then_some(Self { uri, saved })
    }

    fn entries(self) -> Entries {
        let mut entries = Entries::default();
        if let Some(uri) = self.uri {
            entries.set(Entry::of(Arc::new(uri)));
        }
        if let Some(saved) = self.saved {
            entries.set(Entry::of(Arc::new(saved)));
        }
        entries
    }

    /// Run `f`, a part of the running unit's answer, under them.
    pub fn answering<T>(self, f: impl FnOnce() -> T) -> T {
        request_scope::enter(self.entries(), f)
    }

    /// The same, of a future.
    pub fn speaking<F: Future>(self, fut: F) -> impl Future<Output = F::Output> {
        request_scope::install(move || self.entries(), fut)
    }
}

/// What the unit read of its reader's language, which its answer then depends on: held by
/// the edge that says so on the answer.
#[derive(Clone, Default)]
pub struct LocaleRead(Arc<Mutex<Option<SourcedLocale>>>);

impl LocaleRead {
    /// The last language read under this mark, the one the answer is written in where a layer
    /// changed it on the way, and the furthest from a cache of what decided any.
    pub fn read(&self) -> Option<SourcedLocale> {
        *self.0.lock()
    }

    fn mark(&self, read: SourcedLocale) {
        let mut held = self.0.lock();
        let source = held.map_or(read.source, |held| held.source.max(read.source));
        *held = Some(SourcedLocale { source, ..read });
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

/// What a language of the app's is called otherwise, beside the tag it reads as: `iw` and
/// `he`, `nb` and `no`.
pub type OtherNames = Vec<(&'static str, &'static str)>;

/// What the running app speaks.
struct Spoken {
    languages: Cow<'static, [&'static str]>,
    other_names: OtherNames,
    default: Locale,
    wordings: Wordings,
}

/// One per process, as one app runs in it: the last boot's.
static SPOKEN: RwLock<Spoken> = RwLock::new(Spoken {
    languages: Cow::Borrowed(&[ENGLISH.0]),
    other_names: OtherNames::new(),
    default: ENGLISH,
    wordings: Wordings::new(),
});

impl Spoken {
    fn matching(&self, tag: &str) -> Option<Locale> {
        if tag.is_empty() || tag.len() > LONGEST_TAG {
            return None;
        }
        self.reading(tag).or_else(|| {
            let end = tag.find(['-', '_']).unwrap_or(tag.len());
            let (language, rest) = tag.split_at(end);
            let mut names = self.other_names.iter();
            let (_, read) = names.find(|(name, _)| name.eq_ignore_ascii_case(language))?;
            self.reading(&format!("{read}{rest}"))
        })
    }

    fn reading(&self, tag: &str) -> Option<Locale> {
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

/// Whether the app speaks more than one language: read by every request, which has nothing
/// to say of a language otherwise.
static SPEAKS_SEVERAL: AtomicBool = AtomicBool::new(false);

/// The app speaks `languages`, each also asked for by its `other_names`, and `default`, one
/// of them, to whom asks for none; `wordings` says the framework's own sentences in them.
pub fn speak(
    languages: Vec<&'static str>,
    other_names: OtherNames,
    default: &'static str,
    wordings: Wordings,
) {
    SPEAKS_SEVERAL.store(languages.len() > 1, Ordering::Relaxed);
    *SPOKEN.write() = Spoken {
        languages: languages.into(),
        other_names,
        default: Locale(default),
        wordings,
    };
}

/// Whether the app speaks more than one language.
pub fn speaks_several() -> bool {
    SPEAKS_SEVERAL.load(Ordering::Relaxed)
}

/// `english` in the reader's language, where a language holds it: one no language does is
/// the app's own, whose answer depends on no reader. Where theirs alone leaves it out, the
/// answer still depends on it, and is in English.
pub(crate) fn worded(english: &str) -> Option<&'static str> {
    // Never held across the reader's language, which reads the same lock: a boot waiting
    // to write would close it to the second read.
    if !SPOKEN.read().wordings.contains_key(english) {
        return None;
    }
    let reader = reader();
    let said = {
        let spoken = SPOKEN.read();
        let said = spoken.wordings.get(english)?;
        widening(reader.locale.0).find_map(|tag| said.get(tag).copied())
    };
    let locale = match said {
        Some(_) => reader.locale,
        None => marked().map_or(ENGLISH, |read| read.locale),
    };
    mark(SourcedLocale { locale, ..reader });
    said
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
    let reader = reader();
    mark(reader);
    reader.locale
}

/// The language the running unit speaks, unmarked.
fn reader() -> SourcedLocale {
    let (given, source) = given();
    SourcedLocale {
        locale: given.unwrap_or_else(default_locale),
        source,
    }
}

/// The language the running unit was given, and what decided it or its absence.
fn given() -> (Option<Locale>, LocaleSource) {
    let given = request_scope::current_request_ctx(|ctx| {
        // What a call names is read under a mark of its own, so no answer says its source.
        let named = ctx.ambient.read(|named: &NamedLocale| named.0);
        if let Some(locale) = named.or_else(|| ctx.ambient.read(|uri: &UriLocale| uri.0)) {
            return (Some(locale), LocaleSource::Uri);
        }
        let asked = ctx.ambient.read(|asked: &AskedLocale| asked.0);
        match ctx.ambient.read(|saved: &SavedLocale| saved.0) {
            Some(saved) => (saved.or(asked), LocaleSource::Saved),
            None => (asked, LocaleSource::Header),
        }
    });
    given.unwrap_or((None, LocaleSource::Header))
}

fn marked() -> Option<SourcedLocale> {
    request_scope::current_request_ctx(|ctx| ctx.ambient.read(LocaleRead::read))??
}

fn mark(read: SourcedLocale) {
    request_scope::current_request_ctx(|ctx| ctx.ambient.read(|held: &LocaleRead| held.mark(read)));
}

/// The language the running unit was given, unread, or `None` where it was given none.
pub fn spoken_locale() -> Option<Locale> {
    given().0
}

/// What a layer of the running unit read of the language its reader saved.
pub fn saved_locale() -> SavedLocale {
    let saved = request_scope::current_request_ctx(|ctx| ctx.ambient.read(SavedLocale::clone));
    saved.flatten().unwrap_or_default()
}

/// The language the app speaks to whom asks for none.
pub fn default_locale() -> Locale {
    SPOKEN.read().default
}

/// The language a stored record is kept in, whoever it was about: English where the app
/// speaks it, else the app's default.
pub fn record_locale() -> Locale {
    Locale::matching(ENGLISH.0).unwrap_or_else(default_locale)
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
    added.set(Entry::of(Arc::new(NamedLocale(locale))));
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
            other_names: vec![("iw", "he"), ("nb", "no"), ("sh", "sr-Latn")],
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
    fn a_language_is_asked_for_by_its_other_names_too() {
        let app = speaking(&["en", "he", "no", "sr"]);
        for (asked, spoken) in [
            ("iw", "he"),
            ("IW_il", "he"),
            ("nb-NO", "no"),
            ("sh-ME", "sr"),
        ] {
            assert_eq!(app.matching(asked), Some(Locale(spoken)), "{asked}");
        }
        let app = speaking(&["en", "nb"]);
        assert_eq!(app.matching("nb-NO"), Some(Locale("nb")), "its own first");
        assert_eq!(app.matching("iw"), None, "no language of the app's");
    }

    #[test]
    fn a_record_is_kept_in_english_where_the_app_speaks_it_and_in_its_default_elsewhere() {
        speak(vec!["en-GB", "fr"], vec![], "fr", Wordings::new());
        assert_eq!(record_locale(), Locale("en-GB"));
        speak(vec!["de", "fr"], vec![], "fr", Wordings::new());
        assert_eq!(record_locale(), Locale("fr"));
    }

    #[test]
    fn a_payload_naming_no_language_of_the_app_is_told_which_it_speaks_and_never_what_it_wrote() {
        speak(vec!["en", "fr"], vec![], "en", Wordings::new());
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
        speak(vec!["de", "fr"], vec![], "de", Wordings::new());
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
                with_ambient(Arc::new(SavedLocale(Some(Locale("fr")))), async {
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
        use LocaleSource::{Header, Saved, Uri};
        let mark = LocaleRead::default();
        let last = || mark.read().map(|read| (read.locale.0, read.source));
        with_ambient(Arc::new(mark.clone()), async {
            assert_eq!(spoken_locale(), None);
            assert_eq!(last(), None);
            current_locale();
            assert_eq!(last(), Some(("en", Header)), "the default answered");
            with_ambient(Arc::new(AskedLocale(Locale("fr"))), async {
                current_locale();
                assert_eq!(last(), Some(("fr", Header)), "its client's");
                let saved = |saved| {
                    with_ambient(Arc::new(SavedLocale(saved)), async { current_locale().0 })
                };
                assert_eq!(saved(None).await, "fr", "none saved, its client's");
                assert_eq!(last(), Some(("fr", Saved)), "saved, or not");
                assert_eq!(saved(Some(Locale("de"))).await, "de");
                current_locale();
            })
            .await;
        })
        .await;
        assert_eq!(last(), Some(("fr", Saved)), "once saved, always");

        let mark = LocaleRead::default();
        let saved = Arc::new(SavedLocale(Some(Locale("fr"))));
        let read = with_ambient(saved, async { current_locale().0 });
        let under_its_address = with_ambient(Arc::new(UriLocale(Locale("pl"))), read);
        assert_eq!(
            with_ambient(Arc::new(mark.clone()), under_its_address).await,
            "pl"
        );
        let read = mark.read().map(|read| (read.locale.0, read.source));
        assert_eq!(read, Some(("pl", Uri)), "its address decides alone");
    }

    #[tokio::test]
    async fn a_sentence_marks_the_language_it_is_said_in() {
        let wordings = [("gone", [("fr", "parti")].into())].into();
        speak(vec!["en", "fr", "pl"], vec![], "en", wordings);
        for (reader, english, said, marked) in [
            ("fr", "gone", Some("parti"), Some("fr")),
            ("pl", "gone", None, Some("en")),
            ("pl", "an app's own", None, None),
        ] {
            let mark = LocaleRead::default();
            with_ambient(Arc::new(mark.clone()), async {
                with_ambient(Arc::new(AskedLocale(Locale(reader))), async {
                    assert_eq!(worded(english), said);
                })
                .await;
            })
            .await;
            assert_eq!(
                mark.read().map(|read| read.locale.0),
                marked,
                "{reader}: {english}"
            );
        }
    }

    #[tokio::test]
    async fn the_mark_crosses_into_what_the_answer_waits_on_alone() {
        for into in [
            Continuation::Body,
            Continuation::Batch,
            Continuation::Task,
            Continuation::Commit,
            Continuation::Connection,
            Continuation::Envelope,
            Continuation::Answer,
        ] {
            let mark = LocaleRead::default();
            let carried = with_request_scope(None, Correlation::minted(None), async {
                with_ambient(Arc::new(mark.clone()), async {
                    RequestContinuation::capture(into)
                })
                .await
            });
            let carried = carried
                .await
                .expect("a unit is running where it was captured");
            carried.enter(current_locale);
            assert_eq!(
                mark.read().is_some(),
                into == Continuation::Batch,
                "{into:?}"
            );
        }
    }

    #[tokio::test]
    async fn speaking_another_language_inside_a_unit_marks_nothing_and_ends_with_it() {
        let read = LocaleRead::default();
        with_ambient(Arc::new(read.clone()), async {
            with_ambient(Arc::new(UriLocale(Locale("fr"))), async {
                assert_eq!(in_locale(Locale("de"), current_locale), Locale("de"));
                assert_eq!(read.read(), None);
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
