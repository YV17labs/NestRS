//! Covers `src/leftover.rs`: what a table holds that none of its entities says.

use nest_rs_database::__private::{
    BelongsTo, ColumnShape, Entity as _, ForeignKeyShape, IndexShape, Leftover, TableShape,
    Timestamp, leftovers, needed,
};
use nest_rs_orm_macros::entity;
use uuid::Uuid;

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Author {
    id: Uuid,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Article {
    id: Uuid,
    #[column(unique)]
    slug: String,
    #[column(index)]
    title: String,
    author_id: Uuid,
    author: BelongsTo<Author>,
    deleted_at: Option<Timestamp>,
}

/// It reads the rows of [`Article`] too, by a column of its own and by the same key.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(table = "article")]
struct Preview {
    #[column(key)]
    slug: String,
    summary: String,
    deleted_at: Option<Timestamp>,
}

/// Its unique index finds the ratings of an author too.
#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(unique(author_id, score))]
struct Rating {
    id: Uuid,
    author_id: Uuid,
    author: BelongsTo<Author>,
    score: i32,
}

fn index(name: &str, columns: &[&str], unique: bool, live: bool) -> IndexShape {
    IndexShape {
        name: Some(name.into()),
        columns: columns.iter().map(|name| Some((*name).into())).collect(),
        unique,
        live: live.then(|| "deleted_at".into()),
    }
}

fn foreign_key(name: &str, on_delete: &str) -> ForeignKeyShape {
    ForeignKeyShape {
        name: Some(name.into()),
        columns: vec![("author_id".into(), "id".into())],
        tables: vec!["public.author".into(), "author".into()],
        on_delete: on_delete.into(),
    }
}

/// The table of [`Article`] as a draft creates it, each index and key under its name.
fn article() -> TableShape {
    TableShape {
        indexes: vec![
            index("article_pkey", &["id"], true, false),
            index("article_slug_live_key", &["slug"], true, true),
            index("article_title_idx", &["title"], false, false),
            index("article_author_id_idx", &["author_id"], false, false),
        ],
        foreign_keys: vec![foreign_key("article_author_id_fkey", "restrict")],
        ..TableShape::from(Article::info())
    }
}

#[test]
fn what_no_entity_says_is_left_over_and_what_one_says_is_said_by_one_alone() {
    let column = |name: &str| ColumnShape {
        name: name.into(),
        ..article().columns[1].clone()
    };
    let added = |added: &[IndexShape]| {
        let mut held = article();
        held.indexes.extend_from_slice(added);
        held
    };
    let without = |gone: &str, added: IndexShape| {
        let mut held = article();
        held.indexes
            .retain(|index| index.name.as_deref() != Some(gone));
        held.indexes.push(added);
        held
    };
    let mut wider = article();
    wider.columns.extend([column("summary"), column("legacy")]);
    let mut pointed = article();
    pointed
        .foreign_keys
        .insert(0, foreign_key("a_cascade", "cascade"));
    let mut otherwise = article();
    otherwise.foreign_keys = vec![
        foreign_key("z_nothing", "set null"),
        foreign_key("b_cascade", "cascade"),
    ];
    let mut elsewhere = article();
    elsewhere.foreign_keys[0].columns[0].0 = "id".into();

    let of_index = |name: &str| Leftover::Index(name.into());
    let of_key = |name: &str| Leftover::ForeignKey(name.into());
    let of_column = |name: &str| Leftover::Column(name.into());
    for (case, held, left) in [
        ("as drafted", article(), vec![]),
        (
            "two columns",
            wider.clone(),
            vec![of_column("summary"), of_column("legacy")],
        ),
        (
            "the shortest is the one said, whatever its name",
            added(&[index("a_title_slug", &["title", "slug"], false, false)]),
            vec![of_index("a_title_slug")],
        ),
        (
            "of two equal ones, the first by name",
            added(&[index("a_title", &["title"], false, false)]),
            vec![of_index("article_title_idx")],
        ),
        (
            "a unique one no unique one says still refuses two equal rows",
            without(
                "article_title_idx",
                index("article_title_key", &["title"], true, false),
            ),
            vec![of_index("article_title_key")],
        ),
        (
            "a unique one said by a unique one",
            without(
                "article_title_idx",
                index("article_slug_idx", &["slug"], false, false),
            ),
            vec![of_index("article_slug_idx")],
        ),
        (
            "unique over the deleted rows too",
            added(&[index("article_slug_key", &["slug"], true, false)]),
            vec![of_index("article_slug_key")],
        ),
        (
            "of the live rows alone, where a deletion looks through it",
            added(&[index("a_live", &["author_id"], false, true)]),
            vec![of_index("a_live")],
        ),
        (
            "of two on one relation, the one that does what it says",
            pointed,
            vec![of_key("a_cascade")],
        ),
        (
            "where neither does, the first by name",
            otherwise,
            vec![of_key("z_nothing")],
        ),
        (
            "by another column",
            elsewhere,
            vec![of_key("article_author_id_fkey")],
        ),
    ] {
        assert_eq!(leftovers(&[Article::info()], &held), left, "{case}");
    }

    // Its key is a unique index of every row, which stands for no other entity's.
    let both = [Article::info(), Preview::info()];
    assert_eq!(leftovers(&both, &wider), [of_column("legacy")]);
    let held = added(&[index("article_slug_key", &["slug"], true, false)]);
    assert_eq!(leftovers(&both, &held), []);

    let rating = TableShape {
        indexes: vec![
            index("rating_pkey", &["id"], true, false),
            index("rating_author_id_idx", &["author_id"], false, false),
            index(
                "rating_author_id_score_key",
                &["author_id", "score"],
                true,
                false,
            ),
        ],
        foreign_keys: Vec::new(),
        ..TableShape::from(Rating::info())
    };
    let left = leftovers(&[Rating::info()], &rating);
    assert_eq!(left, [of_index("rating_author_id_idx")]);
}

#[test]
fn what_a_table_needs_is_each_index_said_but_one_another_does_the_work_of() {
    let unnamed = |columns, unique, live| IndexShape {
        name: None,
        ..index("", columns, unique, live)
    };
    let of_article = [
        unnamed(&["id"], true, false),
        unnamed(&["slug"], true, true),
        unnamed(&["title"], false, false),
        unnamed(&["author_id"], false, false),
    ];
    assert_eq!(needed(&[Article::info()]), of_article);
    // The key of the other is a unique index of every row, which the live ones' does not stand for.
    let mut of_both = of_article.to_vec();
    of_both.insert(2, unnamed(&["slug"], true, false));
    assert_eq!(needed(&[Article::info(), Preview::info()]), of_both);
    // Said first, the index of the relation is still that of the unique one.
    let of_rating = [
        unnamed(&["author_id", "score"], true, false),
        unnamed(&["id"], true, false),
    ];
    assert_eq!(needed(&[Rating::info()]), of_rating);
}
