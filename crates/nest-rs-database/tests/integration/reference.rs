//! What a write asks of the rows its keys point to, in its own statement: which keys are asked for,
//! and what each policy of its caller asks.

use nest_rs_database::__private::{
    BelongsTo, Changeset, Entity as _, EntityInfo, ErasedCondition, RowFilter, Statement,
    Timestamp, UniqueKey as _, Value,
};
use nest_rs_orm_macros::{column_enum, entity, expression};

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Author {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    name: String,
    deleted_at: Option<Timestamp>,
}

#[column_enum(type = "post_kind")]
enum Kind {
    Note,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(table = "article")]
struct Post {
    id: i64,
    #[column(granted)]
    author_id: Option<i64>,
    author: BelongsTo<Author>,
    #[column(unique)]
    slug: String,
    kind: Kind,
    parent_id: Option<i64>,
    #[relation(key = parent_id)]
    parent: BelongsTo<Post>,
}

/// The same rows, whose relations it does not say.
#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(table = "article")]
struct Draft {
    id: i64,
    author_id: Option<i64>,
    slug: String,
}

/// Who reads the authors of org 1, by one policy, or by two, the second reading the one named.
fn readable(entity: &'static EntityInfo) -> ErasedCondition {
    ErasedCondition::all(by_each(entity))
}

fn by_each(entity: &'static EntityInfo) -> Vec<ErasedCondition> {
    if entity.id != Author::info().id {
        return vec![ErasedCondition::always(), ErasedCondition::always()];
    }
    vec![Author::org_id.eq(1).into(), Author::name.eq("ada").into()]
}

fn caller(left: Vec<ErasedCondition>) -> RowFilter {
    let any = RowFilter::scoped(ErasedCondition::always(), readable);
    any.leaving(left).by_each(by_each)
}

/// Two policies that say nothing of a row.
fn open() -> RowFilter {
    caller(vec![ErasedCondition::always(), ErasedCondition::always()])
}

fn post(author: Option<i64>) -> Changeset {
    let mut post = Changeset::default();
    post.set(Post::slug, "a");
    post.set(Post::author_id, author);
    post
}

fn insert(filter: RowFilter, row: Changeset) -> Statement {
    Statement::insert(Post::info(), filter, row)
}

/// `statement` as a reader says it, its answer left out.
fn text(statement: &Statement) -> String {
    let text = nest_rs_orm::__private::unqualified(statement.text());
    match text.split_once(" RETURNING ") {
        Some((written, _)) => written.to_owned(),
        None => text,
    }
}

const OF_ONE: &str = r#"EXISTS (SELECT 1 FROM "author" AS t2 WHERE t2."id" = $3::int8 AND t2."deleted_at" IS NULL AND "#;

#[test]
fn an_insert_asks_each_policy_for_the_row_its_key_points_to() {
    let insert = insert(open(), post(Some(7)));
    let written = format!(
        "{}{OF_ONE}{}",
        r#"INSERT INTO "article" AS t1 ("author_id", "slug") SELECT $1::int8, $2::text HAVING "#,
        r#"(t2."org_id" = $4::int8 AND t2."name" = $5::text))"#,
    );
    assert_eq!(text(&insert), written);
    let bound = [
        Value::BigInt(7),
        Value::Text("a".into()),
        Value::BigInt(7),
        Value::BigInt(1),
        Value::Text("ada".into()),
    ];
    assert!(insert.values() == bound);

    let met =
        Statement::insert_unless_met(Post::info(), open(), post(Some(7)), &Post::slug.columns());
    let written = format!(r#"{written} ON CONFLICT ("slug") DO NOTHING"#);
    assert_eq!(text(&met), written);
}

/// Where none is asked for, an insert is the one a table with no key would have.
const ALONE: &str = r#"INSERT INTO "article" AS t1 ("id", "author_id", "slug", "kind", "parent_id") VALUES (DEFAULT, $1::int8, $2::text, DEFAULT, DEFAULT)"#;

#[test]
fn a_key_is_asked_for_but_where_it_is_null_or_every_policy_holds_it() {
    let held = |author: i64| -> ErasedCondition { Post::author_id.eq(author).into() };
    let any = ErasedCondition::always;
    let (org, name) = (r#"t2."org_id" = $4::int8"#, r#"t2."name" = $4::text"#);
    let both = r#"(t2."org_id" = $4::int8 AND t2."name" = $5::text)"#;
    for (filter, author, asked) in [
        (open(), None, None),
        (RowFilter::unscoped(), Some(7), None),
        (caller(vec![held(7), held(7)]), Some(7), None),
        (caller(vec![held(7), any()]), Some(7), Some(name)),
        (caller(vec![any(), held(7)]), Some(7), Some(org)),
        // It is held to another value, or its policies are not told apart.
        (caller(vec![held(8), any()]), Some(7), Some(both)),
        (caller(vec![held(7)]), Some(7), Some(both)),
    ] {
        let text = text(&insert(filter, post(author)));
        match asked {
            Some(asked) => {
                let (_, held) = text.split_once(OF_ONE).expect("its author is asked for");
                assert_eq!(held, format!("{asked})"));
            }
            None => assert_eq!(text, ALONE),
        }
    }
}

#[test]
fn a_key_is_asked_for_by_an_entity_that_does_not_say_its_relation() {
    let mut draft = Changeset::default();
    draft.set(Draft::author_id, 7);
    draft.set(Draft::slug, "a");
    let mut insert = Statement::insert(Draft::info(), open(), draft);
    assert!(text(&insert).contains(OF_ONE), "{}", text(&insert));
    let asked = insert.take_references();
    let asked: Vec<_> = asked.iter().map(|key| key.column().to_string()).collect();
    assert_eq!(asked, ["author_id"]);
}

#[test]
fn a_row_that_points_to_itself_is_asked_for_nothing() {
    for (id, asks) in [(3, false), (4, true)] {
        let mut row = post(None);
        row.set(Post::id, id);
        row.set(Post::parent_id, 3);
        let text = text(&insert(open(), row));
        assert_eq!(text.contains(r#"FROM "article" AS t2"#), asks, "{text}");
    }
}

/// What it holds is known once the row is written, past the unique keys, which tell of others.
#[test]
fn a_key_the_statement_computes_is_never_sent_for_a_caller() {
    for (filter, refused) in [(open(), true), (RowFilter::unscoped(), false)] {
        let mut row = post(None);
        row.set(Post::author_id, expression!("{4_i64} + 3" as i64));
        let insert = insert(filter, row);
        let why = insert.values().iter().find_map(|value| match value {
            Value::Refused(_, why) => Some(*why),
            _ => None,
        });
        let said = why.is_some_and(|why| why.contains("this one is computed"));
        assert_eq!(said, refused, "{}", insert.text());
    }
}

#[test]
fn what_is_out_of_reach_is_told_from_what_is_not_there_by_a_read_of_its_own() {
    let mut row = post(Some(7));
    row.set(Post::parent_id, 3);
    row.set(Post::kind, expression!("'note'" as Kind));
    let mut insert = insert(open(), row);
    // A text of the source is left to its column, as a row of `VALUES` leaves it.
    assert!(
        text(&insert)
            .contains(r#""parent_id") SELECT $1::int8, $2::text, ('note'), $3::int8 HAVING"#),
        "{}",
        text(&insert)
    );
    let read = Statement::referenced(Post::info(), &insert.take_references());
    assert_eq!(
        text(&read),
        concat!(
            r#"SELECT EXISTS (SELECT 1 FROM "author" AS t2 WHERE t2."id" = $1::int8 "#,
            r#"AND t2."deleted_at" IS NULL AND (t2."org_id" = $2::int8 AND t2."name" = $3::text)), "#,
            r#"EXISTS (SELECT 1 FROM "author" AS t3 WHERE t3."id" = $4::int8 "#,
            r#"AND t3."deleted_at" IS NULL), "#,
            r#"EXISTS (SELECT 1 FROM "article" AS t4 WHERE t4."id" = $5::int8), "#,
            r#"EXISTS (SELECT 1 FROM "article" AS t5 WHERE t5."id" = $6::int8)"#,
        )
    );
}
