//! What a write asks of the rows its keys point to, in its own statement: which keys are asked for,
//! and what each policy of its caller asks.

use nest_rs_database::__private::{
    BelongsTo, Changeset, Criteria, Entity as _, EntityInfo, ErasedCondition, RowFilter, Statement,
    Timestamp, UniqueKey as _, Value,
};
use nest_rs_orm_macros::{column_enum, column_group, entity, expression};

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

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Note {
    id: i64,
    author_id: i64,
    author: BelongsTo<Author>,
    deleted_at: Option<Timestamp>,
}

/// The same rows, whose relations it does not say.
#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(table = "article")]
struct Draft {
    id: i64,
    author_id: Option<i64>,
    slug: String,
}

/// What a sheet says of who signed it.
#[column_group]
struct Signed {
    id: Option<i64>,
}

/// The same rows once more, the key read in a group.
#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(table = "article")]
struct Sheet {
    id: i64,
    author: Signed,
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

const OF_ONE: &str =
    r#"EXISTS (SELECT 1 FROM "author" AS t2 WHERE t2."id" = $3::int8 AND t2."deleted_at" IS NULL"#;

#[test]
fn an_insert_asks_each_policy_for_the_row_its_key_points_to() {
    let insert = insert(open(), post(Some(7)));
    let written = format!(
        "{}{OF_ONE}{}",
        r#"INSERT INTO "article" AS t1 ("author_id", "slug") SELECT $1::int8, $2::text HAVING "#,
        r#" AND (t2."org_id" = $4::int8 AND t2."name" = $5::text) FOR KEY SHARE) IS TRUE"#,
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
const ALONE: &str =
    r#"INSERT INTO "article" AS t1 ("author_id", "slug") VALUES ($1::int8, $2::text)"#;

#[test]
fn a_key_is_asked_of_each_policy_that_does_not_hold_it_and_else_to_be_live() {
    let held = |author: i64| -> ErasedCondition { Post::author_id.eq(author).into() };
    let any = ErasedCondition::always;
    let live = "";
    let org = r#" AND t2."org_id" = $4::int8"#;
    let name = r#" AND t2."name" = $4::text"#;
    let both = r#" AND (t2."org_id" = $4::int8 AND t2."name" = $5::text)"#;
    for (filter, author, asked) in [
        (open(), None, None),
        (RowFilter::unscoped(), Some(7), Some(live)),
        (caller(vec![held(7), held(7)]), Some(7), Some(live)),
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
                assert_eq!(held, format!("{asked} FOR KEY SHARE) IS TRUE"));
            }
            None => assert_eq!(text, ALONE),
        }
    }
}

/// The foreign key says that the row is there, and one deleted stays only where its entity keeps it.
#[test]
fn a_row_no_one_is_asked_to_read_is_asked_to_be_live_where_a_deleted_one_stays() {
    let own = |id: i64| {
        let mut own = post(None);
        own.set(Post::parent_id, id);
        own
    };
    let insert = insert(RowFilter::unscoped(), own(7));
    assert!(text(&insert).contains(" VALUES ("), "{}", text(&insert));
    let mut note = Changeset::default();
    note.set(Note::author_id, 7);
    let live = Statement::insert(Note::info(), RowFilter::unscoped(), note.clone());
    assert!(
        text(&live).ends_with(" FOR KEY SHARE) IS TRUE"),
        "{}",
        text(&live)
    );
    // One that is deleted as it is written points where it likes.
    note.set(Note::deleted_at, Timestamp::now());
    let deleted = Statement::insert(Note::info(), RowFilter::unscoped(), note);
    assert!(text(&deleted).contains(" VALUES ("), "{}", text(&deleted));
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
    // `author_id` is the member `id` of its group `author`, and one column all the same.
    let mut sheet = Changeset::default();
    sheet.set(Sheet::author.id, 7);
    sheet.set(Sheet::slug, "a");
    let insert = Statement::insert(Sheet::info(), open(), sheet);
    assert!(text(&insert).contains(OF_ONE), "{}", text(&insert));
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

/// The row it meets holds the key it is met by, whichever side of the upsert says so.
#[test]
fn an_upsert_of_a_row_that_points_to_itself_asks_for_nothing_where_its_key_meets_it() {
    for (key, asks) in [(Post::id.columns(), false), (Post::slug.columns(), true)] {
        let mut row = post(None);
        row.set(Post::id, 3);
        row.set(Post::parent_id, 3);
        let mut changes = Changeset::default();
        changes.set_if_some::<Post, Post, _, _>(Post::parent_id, Some(Post::parent_id.given()));
        let upsert = Statement::insert_or_update(Post::info(), open(), row, &key, open(), changes);
        let text = text(&upsert);
        assert_eq!(text.contains(r#"FROM "article" AS t2"#), asks, "{text}");
    }
}

fn found() -> Criteria {
    let mut asked = Criteria::default();
    asked.filter(Post::slug.eq("b"));
    asked
}

fn given(author: i64) -> Changeset {
    let mut given = Changeset::default();
    given.set_if_some::<Post, Post, _, _>(Post::author_id, Some(author));
    given
}

#[test]
fn an_update_asks_for_the_row_its_key_points_to_before_the_one_it_changes() {
    let of = |place: usize| {
        format!(
            r#"EXISTS (SELECT 1 FROM "author" AS t2 WHERE t2."id" = ${place}::int8 AND t2."deleted_at" IS NULL AND (t2."org_id" = ${}::int8 AND t2."name" = ${}::text) FOR KEY SHARE) IS TRUE"#,
            place + 1,
            place + 2,
        )
    };
    let update = Statement::update(Post::info(), open(), found(), given(7));
    let written = format!(
        r#"UPDATE "article" AS t1 SET "author_id" = $1::int8 WHERE (t1."author_id" = $2::int8 OR {}) AND t1."slug" = $6::text"#,
        of(3)
    );
    assert_eq!(text(&update), written);
    // Of many, some may hold it and others not: all of them are given it, or none.
    let many = Statement::update_many(Post::info(), open(), found(), given(7));
    let written = format!(
        r#"UPDATE "article" AS t1 SET "author_id" = $1::int8 WHERE {} AND t1."slug" = $5::text"#,
        of(2)
    );
    assert_eq!(text(&many), written);

    let mut first = found();
    first.order_by(Post::id.asc());
    let first = Statement::update_many(Post::info(), open(), first, given(7));
    let text = text(&first);
    let (met, changed) = text
        .split_once(r#") UPDATE "#)
        .expect("what it finds first");
    let asked = format!(r#" WHERE {} AND t1."slug" = $4::text "#, of(1));
    assert!(met.contains(&asked), "{met}");
    assert!(!changed.contains("EXISTS"), "{changed}");
}

/// What the insert gives and what the row it met becomes are asked for in one place, each key and
/// value once.
#[test]
fn an_upsert_asks_for_what_either_side_of_it_points_to() {
    let key = Post::slug.columns();
    let upsert = |row, changes| {
        Statement::insert_or_update(Post::info(), open(), row, &key, open(), changes)
    };
    let keys = |mut upsert: Statement| {
        let (_, asked) = upsert.text().split_once(" HAVING ").expect("its keys");
        let (asked, _) = asked.split_once(" ON CONFLICT ").expect("its unique key");
        let asks = asked.matches("EXISTS").count();
        let keys = upsert.take_references();
        assert_eq!(asks, keys.len());
        let keys = keys.iter().map(|key| key.column().to_string());
        keys.collect::<Vec<_>>()
    };
    let brought = |given: Option<i64>| {
        let mut changes = Changeset::default();
        changes.set_if_some::<Post, Post, _, _>(
            Post::parent_id,
            given.is_some().then(|| Post::author_id.given()),
        );
        changes.set_if_some::<Post, Post, _, _>(Post::slug, Some("b"));
        changes
    };
    assert_eq!(keys(upsert(post(Some(7)), given(7))), ["author_id"]);
    assert_eq!(
        keys(upsert(post(Some(7)), given(8))),
        ["author_id", "author_id"]
    );
    // What the insert brings is a key of the relation it is brought to.
    assert_eq!(
        keys(upsert(post(Some(7)), brought(Some(7)))),
        ["author_id", "parent_id"]
    );
    assert_eq!(keys(upsert(post(Some(7)), brought(None))), ["author_id"]);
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
    let read = Statement::referenced(Post::info(), None, &insert.take_references());
    assert_eq!(
        text(&read),
        concat!(
            r#"SELECT false, EXISTS (SELECT 1 FROM "author" AS t2 WHERE t2."id" = $1::int8 "#,
            r#"AND t2."deleted_at" IS NULL AND (t2."org_id" = $2::int8 AND t2."name" = $3::text)), "#,
            r#"EXISTS (SELECT 1 FROM "author" AS t3 WHERE t3."id" = $4::int8 "#,
            r#"AND t3."deleted_at" IS NULL), "#,
            r#"EXISTS (SELECT 1 FROM "article" AS t4 WHERE t4."id" = $5::int8), "#,
            r#"EXISTS (SELECT 1 FROM "article" AS t5 WHERE t5."id" = $6::int8)"#,
        )
    );
    // Of an update, whether the row is there, and holds the key it is given already.
    let mut update = Statement::update(Post::info(), RowFilter::unscoped(), found(), given(7));
    let sought = Some((RowFilter::unscoped(), found()));
    let read = Statement::referenced(Post::info(), sought, &update.take_references());
    let live = r#"t3."id" = $4::int8 AND t3."deleted_at" IS NULL)"#;
    assert_eq!(
        text(&read),
        format!(
            "{}{}{live}, {}{}",
            r#"SELECT EXISTS (SELECT 1 FROM "article" AS t1 WHERE t1."slug" = $1::text), "#,
            r#"EXISTS (SELECT 1 FROM "article" AS t2 WHERE t2."author_id" = $2::int8 AND t2."slug" = $3::text) OR EXISTS (SELECT 1 FROM "author" AS t3 WHERE "#,
            r#"EXISTS (SELECT 1 FROM "author" AS t4 WHERE "#,
            r#"t4."id" = $5::int8 AND t4."deleted_at" IS NULL)"#,
        )
    );
}
