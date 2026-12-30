//! [`resolve_unique_slug`] — a slug no live row holds.

use std::borrow::Cow;

use nest_rs_database::__private::{Column, Condition, Entity};
use uuid::Uuid;

use crate::error::RepoError;
use crate::repo::Repo;

/// How many of `base`, `base-2`, `base-3`, … are asked for, in the one statement.
const CANDIDATES: u32 = 100;

/// `source` as a slug no live row of `E` holds in `column`, among those `among` keeps where it is
/// a condition: `base`, or the first free of `base-2`, `base-3`, … up to a hundred, or past them
/// `base-` and eight hexadecimal digits of chance.
///
/// `base` is `source` in lower-case ASCII letters and digits joined by dashes, its accents dropped,
/// or `fallback` where nothing is left of it. Rows its caller may not read hold theirs too, and a
/// deleted one frees its own. Two calls at once may answer one slug: the unique index refuses the
/// second insert. One past the length its column says is answered all the same: the insert refuses it,
/// by its field and its size.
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
    let slug = slugify(source);
    let base = if slug.is_empty() { fallback } else { &slug };
    let candidates: Vec<String> = (1..=CANDIDATES).map(|nth| numbered(base, nth)).collect();
    let mut held = Repo::<E>::unscoped().filter(column.is_in(candidates.clone()));
    if let Some(among) = among.into() {
        held = held.filter(among);
    }
    let held = held.select(column).all().await?;
    let free = candidates.into_iter().find(|slug| !held.contains(slug));
    Ok(free.unwrap_or_else(|| by_chance(base)))
}

/// `base` for the first, `base-2` for the second.
fn numbered(base: &str, nth: u32) -> String {
    match nth {
        1 => base.to_owned(),
        _ => format!("{base}-{nth}"),
    }
}

fn by_chance(base: &str) -> String {
    let (chance, ..) = Uuid::new_v4().as_fields();
    format!("{base}-{chance:08x}")
}

fn slugify(input: &str) -> String {
    let normalized = transliterate(input);
    let mut slug = String::new();
    let mut last_dash = false;

    for ch in normalized.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }

    slug.trim_end_matches('-').to_owned()
}

/// Map the Latin-1 accented letters to their ASCII base. Non-Latin scripts pass
/// through unchanged, then [`slugify`] drops them.
fn transliterate(input: &str) -> Cow<'_, str> {
    if input.is_ascii() {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        out.push(match ch {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'æ' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
            'Ç' => 'c',
            'È' | 'É' | 'Ê' | 'Ë' => 'e',
            'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
            'Ñ' => 'n',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' => 'o',
            'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
            'Ý' => 'y',
            other => other,
        });
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slug_is_lower_case_letters_and_digits_joined_by_dashes() {
        for (source, slug) in [
            ("Galerie Métropole", "galerie-metropole"),
            ("Café Müller", "cafe-muller"),
            ("  Rust, 2026 -- edition! ", "rust-2026-edition"),
            ("日本 9", "9"),
            ("?!", ""),
        ] {
            assert_eq!(slugify(source), slug, "{source}");
        }
    }

    #[test]
    fn the_first_is_the_slug_and_each_other_says_its_number() {
        assert_eq!(
            [1, 2, 100].map(|nth| numbered("a", nth)),
            ["a", "a-2", "a-100"]
        );
    }

    #[test]
    fn chance_is_eight_digits_and_never_the_same() {
        let (one, other) = (by_chance("a"), by_chance("a"));
        assert_ne!(one, other);
        let digits = one.strip_prefix("a-").expect("the slug first");
        assert!(digits.len() == 8 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()));
    }
}
