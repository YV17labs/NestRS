//! Covers `src/repo_insert_many.rs`: the statements many rows are sent in, and what is refused of
//! them before any is.

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Create, Read};
use nest_rs_database::__private::{Json, Statement, Timestamp, Value};
use nest_rs_orm::__private::{Repo, RepoError, unqualified};
use nest_rs_orm_macros::entity;

use crate::blog::{Author, Comment, Failed, For, NewComment, NewPost, Post, PostStatus, ability};
use crate::unserved;

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Label {
    id: i64,
    name: String,
    words: Option<Vec<String>>,
    #[column(default)]
    position: i32,
}

/// `count` labels, every second of which says nothing of its words.
fn labels(count: usize) -> impl Iterator<Item = NewLabel> {
    (0..count).map(|place| NewLabel {
        name: place.to_string(),
        words: (place % 2 == 0).then(|| vec!["a".into(), "b".into()]),
    })
}

/// One of org 7, who reads its authors and writes the posts of 3.
fn author(rules: &mut RowRules<'_>) {
    let mut org = rules.tenant(7);
    org.can(Read, Author);
    org.can(Create, Post).when(Post::author_id.is_in([3, 4]));
}

fn new(slug: &str) -> NewPost {
    NewPost {
        slug: slug.into(),
        title: "A".into(),
    }
}

/// The lists `statement` binds, the numbers of each.
fn numbers(statement: &Statement) -> Vec<Vec<i64>> {
    let number = |value: &Value| match value {
        Value::BigInt(held) => Some(*held),
        Value::Int(held) => Some((*held).into()),
        Value::Null(_) => Some(0),
        _ => None,
    };
    let numbers = |value: &Value| match value {
        Value::List(_, held) => held.iter().map(number).collect(),
        _ => None,
    };
    statement.values().iter().filter_map(numbers).collect()
}

#[tokio::test]
async fn each_column_is_one_list_whatever_the_number_of_rows() {
    let sent = |count| Repo::<Label>::unscoped().insert_many(labels(count));
    let two = sent(2).statements().expect("a statement").remove(0);
    assert_eq!(
        unqualified(two.text()),
        concat!(
            r#"MERGE INTO "label" AS t1 USING ROWS FROM (unnest($1::int8[]), unnest($2::text[]), "#,
            "unnest($3::int4[]), unnest($4::int4[])) AS nestrs_new (nestrs_place, nestrs_c1, nestrs_f2, nestrs_l2) ON false ",
            r#"WHEN NOT MATCHED THEN INSERT ("name", "words") VALUES (nestrs_new.nestrs_c1, "#,
            "($5::text[])[nestrs_new.nestrs_f2:nestrs_new.nestrs_l2]) RETURNING t1.\"id\", t1.\"name\", ",
            "t1.\"words\", t1.\"position\", nestrs_new.nestrs_place"
        )
    );
    // The places, then where the words of each start and end, none being nowhere.
    assert_eq!(numbers(&two), [[0, 1], [1, 0], [2, 0]]);
    let many = sent(900).statements().expect("a statement");
    assert_eq!(many.len(), 1);
    assert_eq!(many[0].text(), two.text());
    let many = sent(2_500).statements().expect("statements");
    let held: Vec<usize> = many.iter().map(|sent| numbers(sent)[0].len()).collect();
    assert_eq!(held, [1_000, 1_000, 500]);
    // One alone goes as `insert` sends it.
    let one = sent(1_001).statements().expect("statements").remove(1);
    assert!(one.text().starts_with("INSERT INTO "), "{}", one.text());
}

#[tokio::test]
async fn the_keys_of_all_of_them_are_asked_for_once_each() {
    let sent = unserved(For::Caller(ability(author)), async {
        let rows = [("a", 3), ("b", 4), ("c", 3)];
        let rows = rows.map(|(slug, author)| new(slug).set(Post::author_id, author));
        Repo::<Post>::insert_many(rows).statements()
    });
    let sent = sent.await.expect("statements");
    let [sent] = &sent[..] else {
        panic!("one statement");
    };
    let text = unqualified(sent.text());
    let (source, rest) = text
        .split_once(") AS nestrs_new ON false")
        .expect("a source");
    assert_eq!(
        source,
        concat!(
            r#"MERGE INTO "post" AS t1 USING (SELECT * FROM ROWS FROM (unnest($1::int8[]), "#,
            "unnest($2::int8[]), unnest($3::int8[]), unnest($4::text[]), unnest($5::text[]), ",
            "unnest($6::timestamptz[]), unnest($7::timestamptz[])) ",
            "AS nestrs_new (nestrs_place, nestrs_c1, nestrs_c2, nestrs_c3, nestrs_c4, nestrs_c6, nestrs_c7) WHERE NOT EXISTS (SELECT 1 FROM ",
            "ROWS FROM (unnest($8::int8[])) AS nestrs_from (nestrs_key) WHERE NOT EXISTS ",
            r#"(SELECT 1 FROM "author" AS t2 WHERE t2."id" = nestrs_from.nestrs_key "#,
            r#"AND t2."deleted_at" IS NULL AND t2."org_id" = $9::int8 FOR KEY SHARE) IS TRUE)"#
        )
    );
    assert!(
        rest.contains("nestrs_new.nestrs_place, ((t1.\"org_id\" = $10"),
        "{rest}"
    );
    assert_eq!(
        numbers(sent),
        [
            vec![0, 1, 2],
            vec![7; 3],
            vec![3, 4, 3],
            vec![3, 4],
            vec![3, 4]
        ]
    );
}

#[tokio::test]
async fn rows_go_apart_where_they_say_other_columns_and_not_where_one_is_null() {
    let caller = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(7);
            org.can(Create, (Post, Comment));
            org.can(Read, (Post, Author));
        }))
    };
    let comment = |place: i64| NewComment {
        post_id: 1,
        reply_to: None,
        pinned_by: (place % 2 == 0).then_some(1),
        body: "said".into(),
    };
    let sent = unserved(caller(), async {
        let sent = Repo::<Comment>::insert_many((0..10).map(comment)).statements()?;
        assert_eq!(sent.len(), 1);
        let rows = (0..10).map(|place| {
            let status = (place % 3 == 0).then_some(PostStatus::Draft);
            let post = new(&place.to_string()).set(Post::author_id, 3);
            post.set_if_some(Post::status, status)
        });
        Repo::<Post>::insert_many(rows).statements()
    });
    let sent = sent.await.expect("statements");
    // In the order of the first of each.
    let held: Vec<usize> = sent.iter().map(|sent| numbers(sent)[0].len()).collect();
    assert_eq!(held, [4, 6]);
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Shelf {
    id: i64,
    #[column(unique)]
    code: Option<String>,
    #[column(unique)]
    words: Vec<String>,
    #[column(unique)]
    held: Json<Vec<String>>,
    #[column(default)]
    rank: i32,
    #[column(default)]
    size: i32,
}

fn shelf(word: &str) -> NewShelf {
    NewShelf {
        code: None,
        words: vec![word.into()],
        held: Json(vec![word.into()]),
    }
}

#[tokio::test]
async fn a_column_is_the_one_a_row_names_wherever_it_says_it() {
    let sent = |rows| Repo::<Shelf>::unscoped().insert_many(rows).statements();
    let apart = sent([
        shelf("a").set(Shelf::rank, 1),
        shelf("b").set(Shelf::size, 2),
    ]);
    let apart = apart.expect("statements");
    let said = apart.iter().map(|sent| {
        (
            sent.text().contains(r#""rank") "#),
            sent.text().contains(r#""size") "#),
        )
    });
    assert_eq!(said.collect::<Vec<_>>(), [(true, false), (false, true)]);
    let together = sent([
        shelf("a").set(Shelf::rank, 1).set(Shelf::size, 2),
        shelf("b").set(Shelf::size, 3).set(Shelf::rank, 4),
    ]);
    let together = together.expect("a statement");
    assert_eq!(together.len(), 1);
    let held = numbers(&together[0]);
    assert!(held.ends_with(&[vec![1, 4], vec![2, 3]]), "{held:?}");
}

/// A null, an array and a document: each row is asked for as one alone.
#[tokio::test]
async fn rows_whose_key_no_list_holds_go_apart() {
    let shelves = || {
        let rows = [shelf("a"), shelf("b")];
        Repo::<Shelf>::unscoped().insert_many(rows)
    };
    for sent in [
        shelves().or_update(Shelf::code).statements(),
        shelves().or_existing(Shelf::code).statements(),
        shelves().or_existing(Shelf::words).statements(),
        shelves().or_existing(Shelf::held).statements(),
    ] {
        let sent = sent.expect("statements");
        assert_eq!(sent.len(), 2);
        for sent in sent {
            assert!(sent.text().contains(" VALUES "), "{}", sent.text());
        }
    }
}

#[tokio::test]
async fn a_row_its_callers_grants_refuse_is_told_by_its_place_and_nothing_is_sent() {
    // No server listens: what is sent fails otherwise.
    let sent = |rows: Vec<(i64, i64)>| {
        unserved(For::Caller(ability(author)), async {
            let rows = rows
                .into_iter()
                .map(|(org, author)| new("a").set(Post::org_id, org).set(Post::author_id, author));
            Repo::<Post>::insert_many(rows).await.map(drop)
        })
    };
    for (rows, place, refused) in [
        (
            vec![(7, 3), (7, 4), (8, 3)],
            2,
            &["org_id", "author_id"][..],
        ),
        (vec![(7, 3), (8, 5), (8, 3)], 1, &["org_id", "author_id"]),
    ] {
        let Err(Failed::Repo(met)) = sent(rows).await else {
            panic!("a refusal");
        };
        let said = format!(
            "rows[{place}]: the caller's grants do not cover {}",
            refused.join(", ")
        );
        assert_eq!(met.to_string(), said);
        let RepoError::Forbidden { columns, row, .. } = met else {
            panic!("a refusal: {met:?}");
        };
        assert_eq!((columns.len(), row), (refused.len(), Some(place)));
    }
}

#[tokio::test]
async fn a_list_of_no_row_sends_nothing() {
    for of in [For::Job, For::Caller(ability(author)), For::Nobody] {
        let none = unserved(of, async {
            let scoped = Repo::<Post>::insert_many(Vec::<NewPost>::new()).await?;
            assert!(scoped.is_empty());
            Repo::<Label>::unscoped()
                .insert_many([] as [NewLabel; 0])
                .await
        });
        assert!(none.await.expect("no row").is_empty());
    }
}

#[entity]
#[expect(dead_code, reason = "its statement is read, never a row")]
struct Tag {
    id: i64,
    #[column(unique)]
    name: String,
    uses: i64,
    deleted_at: Option<Timestamp>,
}

/// In the order of their keys, one given twice after all the others.
#[tokio::test]
async fn the_rows_already_there_are_met_by_the_values_of_their_keys() {
    let tags = |names: &[&str]| {
        let tag = |(name, uses): (&&str, i64)| NewTag {
            name: (*name).into(),
            uses,
        };
        Repo::<Tag>::unscoped().insert_many(names.iter().zip(1..).map(tag))
    };
    let met = tags(&["b", "a", "b", "c", "b"]).or_existing(Tag::name);
    let met = met.statements().expect("statements");
    let [insert, read, again, last] = &met[..] else {
        panic!("two statements, twice");
    };
    let inserts = concat!(
        r#"INSERT INTO "tag" AS t1 ("name", "uses") SELECT nestrs_new.nestrs_c1, nestrs_new.nestrs_c2 "#,
        "FROM ROWS FROM (unnest($1::text[]), unnest($2::int8[])) AS nestrs_new (nestrs_c1, nestrs_c2) ",
        r#"ON CONFLICT ("name") WHERE t1."deleted_at" IS NULL "#,
    );
    let answers = r#"t1."id", t1."name", t1."uses", t1."deleted_at""#;
    assert_eq!(
        unqualified(insert.text()),
        format!("{inserts}DO NOTHING RETURNING {answers}")
    );
    let reads = format!(
        "SELECT {answers}, nestrs_met.nestrs_place FROM ROWS FROM (unnest($1::int8[]), unnest($2::text[])) \
         AS nestrs_met (nestrs_place, nestrs_k0) JOIN \"tag\" AS t1 ON t1.\"name\" = nestrs_met.nestrs_k0 \
         WHERE t1.\"deleted_at\" IS NULL"
    );
    assert_eq!(unqualified(read.text()), reads);
    assert_eq!((insert.text(), read.text()), (again.text(), last.text()));
    assert_eq!(numbers(insert), [[2, 1, 4]]);
    assert_eq!(numbers(again), [[3, 5]]);

    let met = tags(&["b", "a"]).or_update(Tag::name);
    let met = met.statements().expect("a statement");
    let [upsert] = &met[..] else {
        panic!("one statement");
    };
    assert_eq!(
        unqualified(upsert.text()),
        format!(
            "{inserts}DO UPDATE SET \"uses\" = excluded.\"uses\" \
             WHERE t1.\"deleted_at\" IS NULL RETURNING {answers}, old.\"id\" IS NULL"
        )
    );
}
