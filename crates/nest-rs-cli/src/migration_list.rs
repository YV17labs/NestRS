//! [`MigrationList`] — the `migrations![…]` of a workspace whose migrations are files of SQL: the
//! names it lists, and the place a new one takes.

use std::ops::Range;
use std::path::Path;

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use syn::{Lit, LitStr};

use crate::error::{CliError, CliResult};
use crate::scaffold::Transform;

/// The one list a source holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct MigrationList {
    /// The names it lists, in its order.
    pub(crate) names: Vec<String>,
    /// Where each is written, then its comma where one follows it.
    places: Vec<Vec<Range<usize>>>,
    /// What stands between its brackets.
    inner: Range<usize>,
    /// Where its last name ends, unless a comma follows it.
    open: Option<usize>,
}

impl MigrationList {
    /// The list `source`, the file at `path`, holds; `None` where it holds none. Two are refused.
    pub(crate) fn read(source: &str, path: &Path) -> CliResult<Option<Self>> {
        let mut lists = lists(source).map_err(CliError::invalid_source(path))?;
        match lists.len() {
            0 | 1 => Ok(lists.pop()),
            lists => Err(CliError::MigrationLists {
                path: path.to_path_buf(),
                lists,
            }),
        }
    }

    /// The migration it lists that is named `name` but for its date.
    pub(crate) fn listed(&self, name: &str) -> Option<&str> {
        let mut names = self.names.iter();
        let listed = names.find(|listed| undated(listed) == name);
        listed.map(String::as_str)
    }
}

/// `name` without the `<date>_<number>_` it opens with, where it does.
pub(crate) fn undated(name: &str) -> &str {
    let number = |part: &str| part.chars().all(|c| c.is_ascii_digit());
    match name.splitn(3, '_').collect::<Vec<_>>()[..] {
        [date, place, rest] if number(date) && number(place) => rest,
        _ => name,
    }
}

/// Add `names` at the end of the one list of a source, each on a line of its own.
pub(crate) fn add_migrations(names: Vec<String>) -> Transform {
    Box::new(move |source: &str| {
        let Some(list) = lists(source)?.pop().filter(|_| !names.is_empty()) else {
            return Ok(None);
        };
        let inner = &source[list.inner.clone()];
        let end = list.inner.start + inner.trim_end().len();
        let mut written = source.to_owned();
        let lines = names.iter().map(|name| format!("\n    {name:?},"));
        // A comment that ends the line would take the bracket with it.
        let close = if source[end..list.inner.end].contains('\n') {
            ""
        } else {
            "\n"
        };
        written.insert_str(end, &(lines.collect::<String>() + close));
        if let Some(open) = list.open {
            written.insert(open, ',');
        }
        Ok(Some(written))
    })
}

/// Have the one list of a source hold `name` alone.
pub(crate) fn replace_migrations(name: String) -> Transform {
    Box::new(move |source: &str| {
        let Some(list) = lists(source)?.pop() else {
            return Ok(None);
        };
        let mut written = source.to_owned();
        written.replace_range(list.inner, &format!("{name:?}"));
        Ok(Some(written))
    })
}

/// Take `names` off the one list of a source, each comment beside them left where it is.
pub(crate) fn remove_migrations(names: Vec<String>) -> Transform {
    Box::new(move |source: &str| {
        let Some(list) = lists(source)?.pop() else {
            return Ok(None);
        };
        let mut written = source.to_owned();
        let listed = list.names.iter().zip(&list.places);
        let gone = listed.filter(|(name, _)| names.contains(name));
        let gone: Vec<_> = gone.flat_map(|(_, places)| places).cloned().collect();
        // From the last: what stands before it is where it was.
        for place in gone.into_iter().rev() {
            take(&mut written, place);
        }
        let taken = source.len() - written.len();
        let inner = list.inner.start..list.inner.end - taken;
        if written[inner.clone()].trim().is_empty() {
            written.replace_range(inner, "");
        }
        Ok((taken > 0).then_some(written))
    })
}

/// Take `place` off `source`, the blanks beside it, and its line where nothing else is on it.
fn take(source: &mut String, place: Range<usize>) {
    let blank = |c: char| matches!(c, ' ' | '\t' | '\r');
    let (before, after) = (&source[..place.start], &source[place.end..]);
    let rest = after.trim_start_matches(blank);
    let (mut start, mut end) = (place.start, source.len() - rest.len());
    if rest.starts_with(['\n', ']']) {
        start = before.trim_end_matches(blank).len();
        let is_empty = before[..start].ends_with('\n') && rest.starts_with('\n');
        end += usize::from(is_empty);
    }
    source.replace_range(start..end, "");
}

fn lists(source: &str) -> syn::Result<Vec<MigrationList>> {
    let mut lists = Vec::new();
    find(source.parse::<TokenStream>()?, &mut lists)?;
    Ok(lists)
}

fn find(tokens: TokenStream, lists: &mut Vec<MigrationList>) -> syn::Result<()> {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (nth, tree) in trees.iter().enumerate() {
        let TokenTree::Group(group) = tree else {
            continue;
        };
        let before = &trees[..nth];
        match before {
            [.., TokenTree::Ident(name), TokenTree::Punct(mark)]
                if name == "migrations" && mark.as_char() == '!' =>
            {
                lists.push(list(group)?);
            }
            // The macro's own definition matches, and lists nothing.
            _ if group.delimiter() != Delimiter::None => find(group.stream(), lists)?,
            _ => {}
        }
    }
    Ok(())
}

fn list(group: &Group) -> syn::Result<MigrationList> {
    let mut list = MigrationList {
        inner: group.span_open().byte_range().end..group.span_close().byte_range().start,
        ..MigrationList::default()
    };
    for tree in group.stream() {
        match tree {
            TokenTree::Literal(literal) => {
                let Lit::Str(name) = Lit::new(literal.clone()) else {
                    return Err(syn::Error::new(literal.span(), UNREAD));
                };
                let place = literal.span().byte_range();
                list.names.push(LitStr::value(&name));
                list.open = Some(place.end);
                list.places.push(vec![place]);
            }
            TokenTree::Punct(comma) if comma.as_char() == ',' => {
                list.open = None;
                let last = list.places.last_mut().into_iter();
                last.for_each(|places| places.push(comma.span().byte_range()));
            }
            other => return Err(syn::Error::new(other.span(), UNREAD)),
        }
    }
    Ok(list)
}

const UNREAD: &str = "a list of migrations holds their names alone, each a string";

#[cfg(test)]
mod tests {
    use super::*;

    fn read(source: &str) -> MigrationList {
        let list = MigrationList::read(source, Path::new("lib.rs"));
        list.expect("it is read").expect("a list")
    }

    fn added(source: &str, names: &[&str]) -> String {
        let names = names.iter().map(ToString::to_string).collect();
        let added = add_migrations(names)(source).expect("it is read");
        added.expect("it changes")
    }

    #[test]
    fn a_name_is_added_at_the_end_and_each_comment_stays_where_it_was() {
        let cases = [
            ("migrations![]", "migrations![\n    \"2_b\",\n]"),
            (
                "migrations![\"1_a\"]",
                "migrations![\"1_a\",\n    \"2_b\",\n]",
            ),
            (
                "migrations![\n    \"1_a\", // the first\n]",
                "migrations![\n    \"1_a\", // the first\n    \"2_b\",\n]",
            ),
            (
                "migrations![\n    // none yet: é\n]",
                "migrations![\n    // none yet: é\n    \"2_b\",\n]",
            ),
            (
                "migrations![\n    \"1_a\" /* no comma */\n]",
                "migrations![\n    \"1_a\", /* no comma */\n    \"2_b\",\n]",
            ),
        ];
        for (before, after) in cases {
            let whole = |list| {
                format!("//! é, `migrations![]`\npub const LIST: &[Migration] = orm::{list};\n")
            };
            assert_eq!(added(&whole(before), &["2_b"]), whole(after));
        }
    }

    #[test]
    fn names_are_taken_off_with_their_lines_and_each_comment_stays() {
        let cases = [
            ("[\"2_b\"]", "[]"),
            ("[\n    \"2_b\",\n    \"3_c\",\n]", "[]"),
            (
                "[\n    \"1_a\", // é, the first\n    \"2_b\",\n    \"3_c\",\n]",
                "[\n    \"1_a\", // é, the first\n]",
            ),
            (
                "[\n    \"1_a\",\n    \"2_b\", // for the slug\n    \"3_c\" /* no comma */\n]",
                "[\n    \"1_a\",\n    // for the slug\n    /* no comma */\n]",
            ),
            ("[\"1_a\", \"2_b\", \"3_c\"]", "[\"1_a\",]"),
            (
                "[\n    \"1_a\", \"2_b\",\n    \"3_c\"]",
                "[\n    \"1_a\",\n]",
            ),
        ];
        for (before, after) in cases {
            let whole = |list| {
                format!("//! é, `migrations![]`\npub const LIST: &[M] = orm::migrations!{list};\n")
            };
            let removed = remove_migrations(vec!["2_b".into(), "3_c".into()]);
            let removed = removed(&whole(before)).expect("it is read");
            assert_eq!(removed.as_deref(), Some(&*whole(after)));
        }
    }

    #[test]
    fn what_is_taken_off_after_it_was_added_leaves_no_trace() {
        for list in [
            "[]",
            "[\n    \"1_a\", // the first\n]",
            "[\n    \"1_a\",\n    // none yet\n]",
        ] {
            let whole = format!("pub const LIST: &[M] = migrations!{list};\n");
            let names = ["2_b", "3_c"].map(str::to_owned).to_vec();
            let removed = remove_migrations(names.clone())(&added(&whole, &["2_b", "3_c"]));
            assert_eq!(removed.expect("it is read").as_deref(), Some(&*whole));
        }
    }

    #[test]
    fn one_name_takes_the_place_of_them_all() {
        for list in [
            "[]",
            "[\"1_a\"]",
            "[\n    // é\n    \"1_a\",\n    \"2_b\", // b\n]",
        ] {
            let whole = |list| format!("//! é\npub const LIST: &[M] = orm::migrations!{list};\n");
            let replaced = replace_migrations("3_ab".into())(&whole(list)).expect("it is read");
            assert_eq!(replaced.as_deref(), Some(&*whole("[\"3_ab\"]")));
        }
    }

    #[test]
    fn a_name_is_listed_whatever_its_date() {
        let list =
            read(r#"const LIST: &[M] = migrations!["20260101_000000_add_slug", "m2026_x"];"#);
        assert_eq!(list.names, ["20260101_000000_add_slug", "m2026_x"]);
        assert_eq!(list.listed("add_slug"), Some("20260101_000000_add_slug"));
        assert_eq!(list.listed("m2026_x"), Some("m2026_x"));
        assert_eq!(list.listed("slug"), None);
    }

    #[test]
    fn a_source_holds_no_list_or_one() {
        let path = Path::new("lib.rs");
        for none in ["mod migrator;", "macro_rules! migrations { () => {} }"] {
            assert_eq!(MigrationList::read(none, path).ok().flatten(), None);
        }
        let two = "const A: &[M] = migrations![]; mod b { const B: &[M] = migrations![]; }";
        let refused = MigrationList::read(two, path).expect_err("two lists");
        assert_eq!(
            refused.to_string(),
            "`lib.rs` holds 2 lists `migrations![…]`, and a draft goes at the end of one: keep one"
        );
    }
}
