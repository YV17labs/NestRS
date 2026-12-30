//! A crate's `locales/`, read by rust-i18n's own reader, one file at a time so a
//! mistake names the file holding it.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use icu_locale::fallback::LocaleFallbacker;
use icu_locale::{
    LanguageIdentifier, Locale, LocaleCanonicalizer, LocaleExpander, TransformResult,
};

use crate::forms::FORMS;

/// The folder beside a crate's `Cargo.toml` that holds its sentences.
const FOLDER: &str = "locales";

/// The section of the framework's own sentences, each keyed by its English text.
const FRAMEWORK: &str = "nest_rs.";

/// The sentences one file says, by key: `orders.confirmed`.
struct File {
    path: String,
    /// As a refusal names it: `locales/fr.toml`.
    name: String,
    language: String,
    said: BTreeMap<String, String>,
}

/// What a key says in one language.
pub(crate) enum Sentence<'a> {
    Text(&'a str),
    /// A counted sentence, by form.
    Forms(Vec<(&'a str, &'a str)>),
}

impl<'a> Sentence<'a> {
    pub(crate) fn texts(&self) -> Vec<&'a str> {
        match self {
            Self::Text(text) => vec![text],
            Self::Forms(forms) => forms.iter().map(|(_, text)| *text).collect(),
        }
    }
}

pub(crate) struct Catalog {
    files: Vec<File>,
    /// What refuses the folder itself, whichever sentence is called.
    wrong: Vec<String>,
    other_names: OnceLock<Vec<(String, String)>>,
}

/// A file as it was when read: a macro server outlives the edit of one.
type Stamp = (String, Option<SystemTime>, u64);

/// A folder's sentences, and its files as they were when read.
type Read = (Vec<Stamp>, Arc<Catalog>);

impl Catalog {
    /// The sentences of the crate at `root`; `None` where it has no `locales/`.
    pub(crate) fn of(root: &Path) -> Result<Option<Arc<Self>>, String> {
        static READ: Mutex<BTreeMap<PathBuf, Read>> = Mutex::new(BTreeMap::new());
        let folder = root.join(FOLDER);
        let Some(paths) = listed(&folder)? else {
            return Ok(None);
        };
        let stamps = stamps(&paths)?;
        let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((before, catalog)) = read.get(&folder)
            && *before == stamps
        {
            return Ok(Some(Arc::clone(catalog)));
        }
        let catalog = Arc::new(Self::read(&folder, paths));
        read.insert(folder, (stamps, Arc::clone(&catalog)));
        Ok(Some(catalog))
    }

    fn read(folder: &Path, paths: Vec<String>) -> Self {
        let folder = folder.display().to_string();
        let named = |path: &str| match path.strip_prefix(&folder) {
            Some(beneath) => format!("{FOLDER}{beneath}"),
            None => path.to_owned(),
        };
        let mut files = Vec::new();
        let mut wrong = Vec::new();
        for path in paths {
            let name = named(&path);
            if is_yaml(&path) {
                wrong.push(format!(
                    "`{name}`: write it in TOML; YAML reads `No` as `false` and cuts a text at ` #`"
                ));
                continue;
            }
            let language = language_of(&path).to_owned();
            match rust_i18n::try_load_locales(&folder, |other| other != path, true) {
                Ok(said) if said.keys().eq([&language]) => files.push(File {
                    said: said.into_values().next().unwrap_or_default(),
                    path,
                    name,
                    language,
                }),
                Ok(_) => wrong.push(format!(
                    "`{name}` holds several languages: a file holds one, which its name ends with"
                )),
                Err(why) => wrong.push(why.replace(&folder, FOLDER)),
            }
        }
        wrong.extend(misnamed(&files));
        wrong.extend(empty(&files));
        wrong.extend(unclosed(&files));
        wrong.extend(said_twice(&files));
        wrong.extend(misworded(&files));
        Self {
            files,
            wrong,
            other_names: OnceLock::new(),
        }
    }

    /// Whether a file of sentences is written; one of YAML alone is another library's.
    pub(crate) fn is_written(&self) -> bool {
        !self.files.is_empty()
    }

    /// Whether the folder itself is refused.
    pub(crate) fn is_refused(&self) -> bool {
        !self.wrong.is_empty()
    }

    /// What refuses the folder.
    pub(crate) fn refusal(&self) -> Option<String> {
        self.is_refused().then(|| self.wrong.join("\n"))
    }

    /// Every file, for the build to watch.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|file| file.path.as_str())
    }

    pub(crate) fn languages(&self) -> BTreeSet<&str> {
        self.files
            .iter()
            .map(|file| file.language.as_str())
            .collect()
    }

    /// What a client may call each language otherwise, as the CLDR has it, beside the tag it
    /// reads as: an older code, `iw` of `he`; a longer one, `fra` of `fr`; and the one of a
    /// language written as it, `nb` of `no`.
    pub(crate) fn other_names(&self) -> &[(String, String)] {
        self.other_names
            .get_or_init(|| other_names(&self.languages()))
    }

    /// What `key` says in `language`, with the file saying it.
    pub(crate) fn said<'a>(&'a self, language: &str, key: &str) -> Option<(&'a str, Sentence<'a>)> {
        let of_language = || self.files.iter().filter(|file| file.language == language);
        if let Some(found) = of_language().find_map(|file| {
            let text = file.said.get(key)?;
            Some((file.name.as_str(), Sentence::Text(text)))
        }) {
            return Some(found);
        }
        let under = format!("{key}.");
        let forms: Vec<(&str, &str, &str)> = of_language()
            .flat_map(|file| {
                file.said.iter().filter_map(|(said, text)| {
                    Some((
                        file.name.as_str(),
                        said.strip_prefix(&under)?,
                        text.as_str(),
                    ))
                })
            })
            .collect();
        let (file, ..) = forms.iter().find(|(_, form, _)| FORMS.contains(form))?;
        let forms_said = forms.iter().map(|(_, form, text)| (*form, *text));
        Some((file, Sentence::Forms(forms_said.collect())))
    }

    /// The framework's own sentences the folder says: a language, an English text and
    /// what it says there.
    pub(crate) fn worded(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        let files = self.files.iter();
        files.flat_map(|file| {
            let worded = worded(file);
            worded.map(|(english, said)| (file.language.as_str(), english, said))
        })
    }

    /// The file a sentence missing from `language` belongs in.
    pub(crate) fn home(&self, language: &str, key: &str) -> String {
        let section = key.split_once('.').map_or(key, |(section, _)| section);
        let under = format!("{section}.");
        let holds = |file: &&File| {
            file.language == language && file.said.keys().any(|said| said.starts_with(&under))
        };
        match self.files.iter().find(holds) {
            Some(file) => file.name.clone(),
            None => format!("{FOLDER}/{language}.toml"),
        }
    }
}

/// The names a text writes as `%{name}`.
pub(crate) fn names_in(text: &str) -> impl Iterator<Item = &str> {
    let after = text.split("%{").skip(1);
    after.filter_map(|after| Some(after.split_once('}')?.0))
}

/// `tag`, then each wider one: `zh-Hant-TW`, `zh-Hant`, `zh`.
pub(crate) fn widening(tag: &str) -> impl Iterator<Item = &str> {
    iter::successors(Some(tag), |tag| Some(tag.rsplit_once('-')?.0))
}

/// Every file `folder` holds that rust-i18n reads, sorted; `None` where it holds none.
fn listed(folder: &Path) -> Result<Option<Vec<String>>, String> {
    if !folder.is_dir() {
        return Ok(None);
    }
    let seen = RefCell::new(Vec::new());
    let see = |path: &str| {
        seen.borrow_mut().push(path.to_owned());
        true
    };
    rust_i18n::try_load_locales(&folder.display().to_string(), see, true)?;
    let mut paths = seen.into_inner();
    paths.sort();
    Ok((!paths.is_empty()).then_some(paths))
}

fn stamps(paths: &[String]) -> Result<Vec<Stamp>, String> {
    let stamp = |path: &String| {
        let file = std::fs::metadata(path).map_err(|error| format!("`{path}`: {error}"))?;
        Ok((path.clone(), file.modified().ok(), file.len()))
    };
    paths.iter().map(stamp).collect()
}

fn is_yaml(path: &str) -> bool {
    path.ends_with(".yml") || path.ends_with(".yaml")
}

/// The last part of a file's name before its extension: `fr` in `orders.fr.toml`.
fn language_of(path: &str) -> &str {
    let stem = Path::new(path).file_stem().and_then(|stem| stem.to_str());
    let stem = stem.unwrap_or_default();
    stem.rsplit_once('.').map_or(stem, |(_, language)| language)
}

/// Each file whose name ends with no language tag, or with one spelled otherwise.
fn misnamed(files: &[File]) -> impl Iterator<Item = String> {
    files.iter().filter_map(|file| {
        let File { name, language, .. } = file;
        match spelled(language) {
            Some(tag) if tag == *language => None,
            Some(tag) => Some(format!("`{name}`: `{language}` is no language tag: write `{tag}`")),
            None => Some(format!(
                "`{name}`: `{language}` is no language tag; a file's name ends with one, as `fr.toml`"
            )),
        }
    })
}

/// `tag` as the Unicode CLDR spells it, `en-GB` for `en-UK`; `None` where it knows no such
/// language. A folder's word of two or three letters may be one: `api` is, and `new`.
fn spelled(tag: &str) -> Option<String> {
    let tag = LanguageIdentifier::try_from_str(&tag.replace('_', "-")).ok()?;
    let mut tag = tag.into();
    LocaleCanonicalizer::new_extended().canonicalize(&mut tag);
    let mut language = LanguageIdentifier::from(tag.id.language);
    let known = LocaleExpander::new_extended().maximize(&mut language);
    (known == TransformResult::Modified).then(|| tag.to_string())
}

/// Read off every code of two and three letters, since the CLDR maps a name to its language
/// and not the other way.
fn other_names(languages: &BTreeSet<&str>) -> Vec<(String, String)> {
    let spoken: BTreeSet<&str> = languages
        .iter()
        .filter_map(|language| language.split('-').next())
        .collect();
    let canonicalizer = LocaleCanonicalizer::new_extended();
    let parents = LocaleFallbacker::new();
    let letters = || (b'a'..=b'z').map(char::from);
    let ends = || iter::once(String::new()).chain(letters().map(String::from));
    let codes = letters().flat_map(|first| {
        letters().flat_map(move |second| ends().map(move |end| format!("{first}{second}{end}")))
    });
    let tag_of = |code: &str| {
        Locale::try_from_str(code)
            .ok()
            .filter(|tag| !tag.id.is_unknown())
    };
    let parent = |tag: &Locale| {
        let config = parents.for_config(Default::default());
        let mut wider = config.fallback_for(tag.into());
        wider.step();
        Some(wider.get().into_locale()).filter(|tag| !tag.id.is_unknown())
    };
    // What each language written is a form of: `no`, of an app writing `nb`.
    let written: Vec<(&str, Locale)> = spoken
        .iter()
        .filter_map(|language| Some((*language, parent(&tag_of(language)?)?)))
        .collect();
    let read = |code: &str| {
        let mut own = tag_of(code)?;
        canonicalizer.canonicalize(&mut own);
        let asked = [Some(own.clone()), parent(&own)].into_iter().flatten();
        let is_spoken = |tag: &Locale| spoken.contains(tag.id.language.as_str());
        if let Some(tag) = asked.clone().find(is_spoken) {
            return Some(tag.to_string());
        }
        let mut written = written.iter();
        let (language, _) = written.find(|(_, parent)| asked.clone().any(|tag| tag == *parent))?;
        Some((*language).to_owned())
    };
    codes
        .filter(|code| !spoken.contains(code.as_str()))
        .filter_map(|code| Some((read(&code)?, code)))
        .map(|(read, code)| (code, read))
        .collect()
}

fn unclosed(files: &[File]) -> impl Iterator<Item = String> {
    files.iter().flat_map(|file| {
        let is_open = |text: &str| text.split("%{").skip(1).any(|after| !after.contains('}'));
        let open = file.said.iter().filter(move |(_, text)| is_open(text));
        open.map(|(key, _)| format!("`{}`: `{key}` holds a `%{{` nothing closes", file.name))
    })
}

fn empty(files: &[File]) -> impl Iterator<Item = String> {
    files.iter().flat_map(|file| {
        let empty = file.said.iter().filter(|(_, text)| text.is_empty());
        empty.map(|(key, _)| format!("`{}`: `{key}` is empty, or a list", file.name))
    })
}

fn worded(file: &File) -> impl Iterator<Item = (&str, &str)> {
    let said = file.said.iter();
    said.filter_map(|(key, text)| Some((key.strip_prefix(FRAMEWORK)?, text.as_str())))
}

/// Each sentence of the framework's worded with other values than its English holds.
fn misworded(files: &[File]) -> impl Iterator<Item = String> {
    files.iter().flat_map(|file| {
        let names = |text| names_in(text).collect::<BTreeSet<_>>();
        let differ = worded(file).filter(move |(english, said)| names(english) != names(said));
        differ.map(|(english, _)| {
            format!(
                "`{}`: `{english}` is worded with other `%{{…}}` than its English holds",
                file.name
            )
        })
    })
}

fn said_twice(files: &[File]) -> Vec<String> {
    let mut first: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    let mut twice = Vec::new();
    for file in files {
        for key in file.said.keys() {
            if let Some(before) = first.insert((&file.language, key), &file.name) {
                twice.push(format!(
                    "`{key}` is said twice in `{}`: in `{before}` and in `{}`",
                    file.language, file.name
                ));
            }
        }
    }
    twice
}
