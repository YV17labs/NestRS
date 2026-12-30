//! The plural forms each language takes, as CLDR states them.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use icu_locale::Locale;
use icu_plurals::{PluralCategory, PluralRules};

/// Every key a counted sentence may hold: Unicode's two explicit numbers, then
/// CLDR's categories.
pub(crate) const FORMS: [&str; 8] = ["0", "1", "zero", "one", "two", "few", "many", "other"];

/// One category a language takes.
#[derive(Clone)]
struct Taken {
    form: &'static str,
    /// The first whole numbers under a million taking it: past the explicit forms, enough to
    /// tell one from several. None where only a larger number, or a fraction, does.
    numbers: Vec<u64>,
}

fn is_literal(form: &str) -> bool {
    matches!(form, "0" | "1")
}

/// Whether `form`, one of `forms` in `language`, is said for one number alone, and may leave
/// a value out: an explicit one, or one of the CLDR's no second number takes.
pub(crate) fn is_said_once(language: &str, form: &str, forms: &[&str]) -> bool {
    let explicit = |number: &&u64| forms.contains(&number.to_string().as_str());
    is_literal(form)
        || taken(language).iter().any(|taken| {
            let left = taken.numbers.iter().filter(|number| !explicit(number));
            taken.form == form && !taken.numbers.is_empty() && left.count() <= 1
        })
}

/// How many numbers of a form are kept, two past the two explicit ones.
const KEPT: usize = 4;

/// What refuses `forms`, which `key` holds in `language`: a form a number takes and
/// none says, or one that is never said.
pub(crate) fn refusals(language: &str, key: &str, forms: &[&str]) -> Vec<String> {
    let taken = taken(language);
    let said = |form: &str| forms.contains(&form);
    let missing = taken.iter().filter_map(|Taken { form, numbers }| {
        if said(form) {
            return None;
        }
        if *form == "other" {
            return Some(format!(
                "`{key}` lacks `other`, which every counted sentence says"
            ));
        }
        let number = numbers.iter().find(|number| !said(&number.to_string()))?;
        Some(format!(
            "`{key}` lacks `{form}`, the form {number} takes in `{language}`"
        ))
    });
    let never = forms.iter().filter_map(|form| {
        if !FORMS.contains(form) {
            let known = FORMS.map(|form| format!("`{form}`")).join(", ");
            return Some(format!("`{key}.{form}` is no plural form: one of {known}"));
        }
        let is_said = is_literal(form) || taken.iter().any(|taken| taken.form == *form);
        let instead = match *form {
            "zero" => ": write `0`",
            "one" => ": write `1`",
            _ => "",
        };
        (!is_said).then(|| format!("`{key}.{form}` is never said in `{language}`{instead}"))
    });
    missing.chain(never).collect()
}

/// Read once per language: each counted sentence of a crate asks again.
fn taken(language: &str) -> Vec<Taken> {
    static READ: Mutex<BTreeMap<String, Vec<Taken>>> = Mutex::new(BTreeMap::new());
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(taken) = read.get(language) {
        return taken.clone();
    }
    let taken = computed(language);
    read.insert(language.to_owned(), taken.clone());
    taken
}

fn computed(language: &str) -> Vec<Taken> {
    // A tag that is none is refused with its file.
    let rules = Locale::try_from_str(language)
        .ok()
        .and_then(|locale| PluralRules::try_new_cardinal((&locale).into()).ok());
    let Some(rules) = rules else {
        return Vec::new();
    };
    let mut taken: Vec<Taken> = rules
        .categories()
        .map(|category| Taken {
            form: named(category),
            numbers: Vec::new(),
        })
        .collect();
    for number in (0..=1000).chain((2..1000).map(|thousand| thousand * 1000)) {
        let form = named(rules.category_for(number));
        let held = taken.iter_mut().find(|taken| taken.form == form);
        if let Some(held) = held.filter(|held| held.numbers.len() < KEPT) {
            held.numbers.push(number);
        }
    }
    taken
}

fn named(category: PluralCategory) -> &'static str {
    match category {
        PluralCategory::Zero => "zero",
        PluralCategory::One => "one",
        PluralCategory::Two => "two",
        PluralCategory::Few => "few",
        PluralCategory::Many => "many",
        PluralCategory::Other => "other",
    }
}
