//! [`resolve_unique_slug`] — a slug no live row holds.

use std::iter;

use icu_normalizer::DecomposingNormalizerBorrowed;
use nest_rs_database::__private::{Column, ColumnSize, Condition, Entity};
use uuid::Uuid;

use crate::error::RepoError;
use crate::repo::Repo;

/// How many of `base`, `base-2`, `base-3`, … are asked for, in the one statement.
const CANDIDATES: u32 = 100;
/// How many characters a slug has at most, where its column holds no fewer.
const MOST: usize = 255;
/// How many it takes at least: one of its text, a dash and the digits of chance.
const LEAST: usize = 10;

/// `source` as a slug no live row of `E` holds in `column`, among those `among` keeps where it is
/// a condition: `base`, or the first free of `base-2`, `base-3`, … up to a hundred, or past them
/// `base-` and eight hexadecimal digits of chance.
///
/// `base` is `source` in lower-case ASCII letters and digits joined by dashes, or `fallback` so
/// written where nothing is left of it: an accent is dropped, `æ`, `œ`, `ß`, `ø`, `ł` and `đ` are
/// spelled in ASCII, and any other letter is a dash. A slug is cut to what its column holds, and to
/// 255 characters. A column of fewer than ten is refused, as is a `fallback` nothing is left of
/// where one is needed.
///
/// Rows its caller may not read hold theirs too, and a deleted one frees its own. Two calls at once
/// may answer one slug: the unique index refuses the second insert.
///
/// ```
/// use nest_rs_orm::__private::{RepoError, resolve_unique_slug};
/// use nest_rs_orm_macros::entity;
///
/// #[entity(unique(org_id, slug))]
/// struct Post {
///     id: i64,
///     org_id: i64,
///     slug: String,
/// }
///
/// # async fn read(org_id: i64, title: &str) -> Result<(), RepoError> {
/// let of_the_org = Post::org_id.eq(org_id);
/// let slug = resolve_unique_slug(Post::slug, title, "post", of_the_org).await?;
/// let of_all = resolve_unique_slug(Post::slug, title, "post", None).await?;
/// # Ok(())
/// # }
/// ```
pub async fn resolve_unique_slug<E: Entity>(
    column: Column<E, String>,
    source: &str,
    fallback: &str,
    among: impl Into<Option<Condition<E>>>,
) -> Result<String, RepoError> {
    let (entity, place) = (E::info(), column.place());
    let Some(most) = room(entity.columns[place].size) else {
        return Err(RepoError::other(format!(
            "`{}` is too short: a slug takes {LEAST} characters at least",
            entity.field(place)
        )));
    };
    let mut bases = [source, fallback]
        .into_iter()
        .map(|text| slugify(text, most));
    let Some(base) = bases.find(|slug| !slug.is_empty()) else {
        return Err(RepoError::other(format!(
            "`{}` gets no slug: neither its text nor its fallback holds an ASCII letter or digit",
            entity.field(place)
        )));
    };
    let numbered = (2..=CANDIDATES).map(|nth| ending(&base, &nth.to_string(), most));
    let candidates: Vec<String> = iter::once(base.clone()).chain(numbered).collect();
    let mut held = Repo::<E>::unscoped().filter(column.is_in(candidates.clone()));
    if let Some(among) = among.into() {
        held = held.filter(among);
    }
    let held = held.select(column).all().await?;
    let free = candidates.into_iter().find(|slug| !held.contains(slug));
    Ok(free.unwrap_or_else(|| by_chance(&base, most)))
}

/// How many characters a slug has at most in a column of `size`, or none where none fits.
fn room(size: Option<ColumnSize>) -> Option<usize> {
    let most = match size {
        Some(ColumnSize::Length(most)) => usize::try_from(most).map_or(MOST, |most| most.min(MOST)),
        _ => MOST,
    };
    (most >= LEAST).then_some(most)
}

fn by_chance(base: &str, most: usize) -> String {
    let (chance, ..) = Uuid::new_v4().as_fields();
    ending(base, &format!("{chance:08x}"), most)
}

/// `base-end`, `base` cut to leave its room.
fn ending(base: &str, end: &str, most: usize) -> String {
    format!("{}-{end}", cut(base, most - end.len() - 1))
}

/// The first `most` characters of `slug`, all ASCII, and no dash at its end.
fn cut(slug: &str, most: usize) -> &str {
    slug.get(..most).unwrap_or(slug).trim_end_matches('-')
}

fn slugify(text: &str, most: usize) -> String {
    let mut slug = String::new();
    let apart = DecomposingNormalizerBorrowed::new_nfkd().normalize_iter(text.chars());
    for letter in apart.flat_map(char::to_lowercase) {
        if slug.len() >= most {
            break;
        }
        match letter {
            'a'..='z' | '0'..='9' => slug.push(letter),
            // An accent, which stands apart from its letter here.
            '\u{300}'..='\u{36f}' => {}
            'æ' => slug.push_str("ae"),
            'œ' => slug.push_str("oe"),
            'ß' => slug.push_str("ss"),
            'ø' => slug.push('o'),
            'ł' => slug.push('l'),
            'đ' => slug.push('d'),
            _ if slug.is_empty() || slug.ends_with('-') => {}
            _ => slug.push('-'),
        }
    }
    cut(&slug, most).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slug_is_lower_case_letters_and_digits_joined_by_dashes() {
        for (source, slug) in [
            ("Galerie Métropole", "galerie-metropole"),
            ("Cafe\u{301} Müller", "cafe-muller"),
            ("Œuvre, Æsir & Straße", "oeuvre-aesir-strasse"),
            ("Łódź Øre Đà Nẵng", "lodz-ore-da-nang"),
            ("  Rust, 2026 -- edition! ", "rust-2026-edition"),
            ("日本 9", "9"),
            ("?!", ""),
        ] {
            assert_eq!(slugify(source, MOST), slug, "{source}");
        }
    }

    #[test]
    fn a_slug_takes_ten_characters_at_least_and_255_at_most() {
        let of = |length| room(Some(ColumnSize::Length(length)));
        assert_eq!([9, 10, 500].map(of), [None, Some(10), Some(255)]);
        assert_eq!(room(None), Some(255));
    }

    #[test]
    fn a_slug_and_its_ending_hold_in_its_column() {
        assert_eq!(slugify(&"a".repeat(300_000), MOST), "a".repeat(MOST));
        assert_eq!(slugify("abcdefghi jkl", 10), "abcdefghi", "no dash last");
        assert_eq!(slugify("abcdefghiß", 10), "abcdefghis");
        for (base, end, slug) in [
            ("abcdefghij", "2", "abcdefgh-2"),
            ("abcdefg-ij", "2", "abcdefg-2"),
            ("abcdefghij", "100", "abcdef-100"),
            ("a", "100", "a-100"),
        ] {
            assert_eq!(ending(base, end, 10), slug);
        }
    }

    #[test]
    fn chance_is_eight_digits_and_never_the_same() {
        let (one, other) = (by_chance("abc", LEAST), by_chance("abc", LEAST));
        assert_ne!(one, other);
        let digits = one.strip_prefix("a-").expect("the slug first");
        assert!(digits.len() == 8 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()));
    }
}
