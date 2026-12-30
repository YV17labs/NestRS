//! [`Names`] — how a statement writes a name, and what an index or a key it makes is named.

use std::fmt;

use aws_lc_rs::digest::{SHA256, digest};
use nest_rs_core::__private::hex;
use serde::Deserialize;

use super::standing::Standing;

/// How many bytes of a name the server keeps.
const KEPT: usize = 63;

/// A table, a type or an index: what the catalog calls it, unquoted.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize)]
pub(super) struct Name {
    pub(super) schema: String,
    pub(super) name: String,
}

impl Name {
    pub(super) fn new(schema: &str, name: &str) -> Self {
        Self {
            schema: schema.into(),
            name: name.into(),
        }
    }

    /// `name` in its schema.
    pub(super) fn beside(&self, name: &str) -> Self {
        Self::new(&self.schema, name)
    }
}

/// Whole: `billing.invoice`.
impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.schema, self.name)
    }
}

/// What an index or a key is made for, which its name ends with, in Postgres's own words.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Suffix {
    PrimaryKey,
    Unique,
    /// Unique among the rows no one deleted.
    UniqueLive,
    Index,
    ForeignKey,
    NotNull,
}

impl Suffix {
    /// What ends the name of an index, unique or not, over the rows no one deleted or over all.
    pub(super) fn of(unique: bool, live: bool) -> Self {
        match (unique, live) {
            (true, true) => Self::UniqueLive,
            (true, false) => Self::Unique,
            _ => Self::Index,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::PrimaryKey => "pkey",
            Self::Unique => "key",
            Self::UniqueLive => "live_key",
            Self::Index => "idx",
            Self::ForeignKey => "fkey",
            Self::NotNull => "not_null",
        }
    }
}

/// The name of what `table` has on `columns`, and whether the server would have cut it.
pub(super) fn derived(table: &str, columns: &[String], suffix: Suffix) -> String {
    let named = [table]
        .into_iter()
        .chain(columns.iter().map(String::as_str));
    let named: Vec<_> = named.chain([suffix.word()]).collect();
    let whole = named.join("_");
    if whole.len() <= KEPT {
        return whole;
    }
    // Cut, two would be one: the end tells them apart.
    let of = digest(&SHA256, whole.as_bytes());
    let told = hex(&of.as_ref()[..4], &mut [0; 8]).to_owned();
    format!("{}_{told}", cut(&whole, KEPT - 9))
}

/// The first `bytes` of `name`, or fewer: no letter is halved.
fn cut(name: &str, bytes: usize) -> &str {
    let mut end = bytes.min(name.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

/// `wanted`, or the next one no one of `taken` has, as the server numbers them.
pub(super) fn free(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut number = 0;
    let mut name = wanted.to_owned();
    while taken(&name) {
        number += 1;
        let digits = number.to_string();
        name = format!("{}{digits}", cut(wanted, KEPT - digits.len()));
    }
    name
}

/// The names of what stands, as a statement writes them on the app's own path.
#[derive(Clone, Copy)]
pub(super) struct Names<'a>(pub(super) &'a Standing);

impl Names<'_> {
    /// `name` as the server's `quote_ident` writes it.
    pub(super) fn one(self, name: &str) -> String {
        let plain = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            && !self.0.words.contains(name);
        match plain {
            true => name.to_owned(),
            false => format!("\"{}\"", name.replace('"', "\"\"")),
        }
    }

    /// `names`, one after the other.
    pub(super) fn list(self, names: &[String]) -> String {
        let names: Vec<_> = names.iter().map(|name| self.one(name)).collect();
        names.join(", ")
    }

    /// The table or the index `name`, its schema first where the path does not find it alone.
    pub(super) fn relation(self, name: &Name) -> String {
        self.found(name, |name| self.0.taken.contains(name))
    }

    /// The type `name`, as [`relation`](Self::relation) writes one.
    pub(super) fn of_type(self, name: &Name) -> String {
        self.found(name, |name| {
            self.0.types.iter().any(|held| held.name == *name)
        })
    }

    /// `name` in a sentence or in an answer: as a person says it, unquoted.
    pub(super) fn said(self, name: &Name) -> String {
        let taken = |name: &Name| {
            self.0.taken.contains(name) || self.0.types.iter().any(|held| held.name == *name)
        };
        match self.is_found(name, taken) {
            true => name.name.clone(),
            false => name.to_string(),
        }
    }

    /// What names the key a line makes, where the server would cut the name it gives by itself.
    pub(super) fn constraint(self, table: &Name, columns: &[String], suffix: Suffix) -> String {
        let named = derived(&table.name, columns, suffix);
        match named.ends_with(suffix.word()) {
            true => String::new(),
            false => format!(" CONSTRAINT {}", self.one(&named)),
        }
    }

    fn found(self, name: &Name, stands: impl Fn(&Name) -> bool) -> String {
        match self.is_found(name, stands) {
            true => self.one(&name.name),
            false => format!("{}.{}", self.one(&name.schema), self.one(&name.name)),
        }
    }

    /// Whether the path alone finds `name`, or makes it where nothing has it yet.
    fn is_found(self, name: &Name, stands: impl Fn(&Name) -> bool) -> bool {
        self.0.home(&name.name, stands) == Some(&name.schema)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn columns(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    /// `post` in both schemas of the path and `invoice` in the second, `state` a type of the first.
    fn standing() -> Standing {
        let name = |schema: &str, name: &str| json!({ "schema": schema, "name": name });
        let state = json!({ "name": name("app", "state"), "labels": [], "stored_in": [] });
        let standing = json!({
            "path": ["app", "public"], "schemas": [], "words": ["order"], "tables": [],
            "taken": [name("app", "post"), name("public", "post"), name("public", "invoice")],
            "types": [state], "functions": [],
        });
        serde_json::from_value(standing).expect("what stands")
    }

    #[test]
    fn a_name_is_what_postgres_would_give() {
        let cases = [
            (
                "post",
                &["org_id", "slug"][..],
                Suffix::Unique,
                "post_org_id_slug_key",
            ),
            ("post", &["slug"], Suffix::UniqueLive, "post_slug_live_key"),
            ("post", &["slug"], Suffix::Index, "post_slug_idx"),
            ("post", &["org_id"], Suffix::ForeignKey, "post_org_id_fkey"),
            ("post", &["org_id"], Suffix::NotNull, "post_org_id_not_null"),
            ("post", &[], Suffix::PrimaryKey, "post_pkey"),
        ];
        let standing = standing();
        for (table, on, suffix, name) in cases {
            let on = columns(on);
            assert_eq!(derived(table, &on, suffix), name);
            let table = Name::new("app", table);
            assert_eq!(Names(&standing).constraint(&table, &on, suffix), "");
        }
    }

    #[test]
    fn a_name_past_what_the_server_keeps_is_cut_and_told_apart() {
        let (long, standing) = ("é".repeat(30), standing());
        let [one, other] = ["org_id", "org_ids"].map(|on| {
            let on = columns(&[on]);
            let named = derived(&long, &on, Suffix::ForeignKey);
            let table = Name::new("app", &long);
            let said = Names(&standing).constraint(&table, &on, Suffix::ForeignKey);
            assert_eq!(said, format!(" CONSTRAINT \"{named}\""));
            named
        });
        assert_ne!(one, other);
        assert!(one.len() <= KEPT && other.len() <= KEPT, "{one} {other}");
        assert!(one.starts_with(&"é".repeat(27)), "{one}");
    }

    #[test]
    fn a_name_another_has_takes_the_next_number() {
        let taken = ["post_slug_idx", "post_slug_idx1"];
        assert_eq!(
            free("post_slug_idx", |name| taken.contains(&name)),
            "post_slug_idx2"
        );
        let whole = "a".repeat(KEPT);
        let next = free(&whole, |name| name == whole);
        assert_eq!(next, format!("{}1", "a".repeat(KEPT - 1)));
    }

    #[test]
    fn a_name_is_quoted_and_placed_only_where_the_server_needs_it() {
        let standing = standing();
        let names = Names(&standing);
        for (name, written) in [
            ("post", "post"),
            ("_p2", "_p2"),
            ("order", "\"order\""),
            ("Post", "\"Post\""),
            ("2nd", "\"2nd\""),
            ("été", "\"été\""),
            ("a\"b", "\"a\"\"b\""),
        ] {
            assert_eq!(names.one(name), written);
        }
        for (schema, name, written) in [
            ("app", "post", "post"),
            ("public", "post", "public.post"),
            ("public", "invoice", "invoice"),
            ("app", "invoice", "app.invoice"),
            ("app", "order", "\"order\""),
            ("billing", "order", "billing.\"order\""),
        ] {
            assert_eq!(names.relation(&Name::new(schema, name)), written);
        }
        assert_eq!(names.said(&Name::new("app", "order")), "order");
        assert_eq!(names.said(&Name::new("billing", "order")), "billing.order");
        assert_eq!(names.of_type(&Name::new("app", "state")), "state");
        assert_eq!(standing.table_of("invoice"), Name::new("public", "invoice"));
        assert_eq!(standing.table_of("comment"), Name::new("app", "comment"));
        assert_eq!(
            standing.table_of("billing.post"),
            Name::new("billing", "post")
        );
    }
}
