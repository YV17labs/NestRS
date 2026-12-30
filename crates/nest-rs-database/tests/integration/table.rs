//! The statement a select writes: its text, and the values bound beside it.

use nest_rs_database::__private::{Criteria, Entity, RowFilter, Statement, Timestamp, Value};
use nest_rs_orm::__private::{Repo, unqualified};
use nest_rs_orm_macros::{column_enum, entity};

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(table = "billing.invoice")]
struct Invoice {
    id: i64,
    #[column(name = "ref")]
    reference: String,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Post {
    id: i64,
    #[column(name = "removed_at")]
    deleted_at: Option<Timestamp>,
}

/// The column under another name of the entity's says something else.
#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Audit {
    id: i64,
    #[column(name = "deleted_at")]
    removed_at: Option<Timestamp>,
}

const INVOICES: &str = r#"SELECT t1."id", t1."ref" FROM "billing"."invoice" AS t1"#;
const POSTS: &str =
    r#"SELECT t1."id", t1."removed_at" FROM "post" AS t1 WHERE t1."removed_at" IS NULL"#;
const AUDITS: &str = r#"SELECT t1."id", t1."deleted_at" FROM "audit" AS t1"#;

#[column_enum(type = "seat.mood")]
enum Mood {
    Calm,
    Angry,
}

/// Its key is not in the order of its columns.
#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Seat {
    note: i64,
    #[column(key)]
    row: i64,
    #[column(key)]
    mood: Mood,
}

/// The one reading the ten rows of `E` after the one whose key is `last`, of those `asked` asks for.
fn piece<E: Entity>(mut asked: Criteria, last: Vec<Value>) -> Statement {
    asked.by_key(E::info()).expect("an order of the key");
    asked.after(E::info(), last);
    asked.at_most(10);
    Statement::rows(E::info(), RowFilter::unscoped(), asked)
}

/// Compared column by column, or by the first alone, it would be no range of the index of the key,
/// and an enum is read as a text that no column of it compares with.
#[test]
fn what_follows_a_row_is_compared_by_its_whole_key_in_the_types_of_its_columns() {
    let mut asked = Criteria::new();
    asked.offset(Some(3));
    let post = piece::<Post>(asked, vec![Value::BigInt(7)]);
    let after = " AND (t1.\"id\") > ($1::int8) ORDER BY t1.\"id\" ASC LIMIT $2::int8";
    let posts = unqualified(POSTS);
    let text = unqualified(post.text());
    assert_eq!(text, format!("{posts}{after}"));
    assert_eq!(post.values(), [Value::BigInt(7), Value::BigInt(10)]);
    let mut asked = Criteria::new();
    asked.order_by(Seat::row.desc());
    let last = vec![Value::BigInt(7), Value::Text("calm".into())];
    let seat = piece::<Seat>(asked, last);
    let text = unqualified(seat.text());
    let (_, asked) = text.split_once(" WHERE ").expect("what is asked");
    assert_eq!(
        asked,
        concat!(
            r#"(t1."row", t1."mood") < ($1::int8, $2::text::"seat"."mood") "#,
            r#"ORDER BY t1."row" DESC, t1."mood" DESC LIMIT $3::int8"#,
        )
    );
}

#[test]
fn a_select_writes_its_columns_its_table_and_its_live_rows_and_binds_every_value() {
    let invoices = || Repo::<Invoice>::unscoped().limit(None);
    let posts = || Repo::<Post>::unscoped().limit(None);
    for (statement, text, values) in [
        (invoices().statement().unwrap(), INVOICES.to_owned(), vec![]),
        (posts().statement().unwrap(), POSTS.to_owned(), vec![]),
        (
            Repo::<Audit>::unscoped().limit(None).statement().unwrap(),
            AUDITS.to_owned(),
            vec![],
        ),
        (
            posts().offset(40).limit(20).statement().unwrap(),
            format!("{POSTS} LIMIT $1::pg_catalog.int8 OFFSET $2::pg_catalog.int8"),
            vec![Value::BigInt(20), Value::BigInt(40)],
        ),
        (
            invoices()
                .limit(20)
                .limit(None)
                .offset(u64::MAX)
                .statement()
                .unwrap(),
            format!("{INVOICES} OFFSET $1::pg_catalog.int8"),
            vec![Value::BigInt(i64::MAX)],
        ),
    ] {
        assert_eq!(statement.text(), text);
        assert_eq!(statement.values(), values);
    }
    let page = invoices().limit(71_077).statement().unwrap();
    assert_eq!(page.to_string(), "SELECT billing.invoice");
    let printed = format!("{page:?}");
    assert!(printed.contains("[bigint]"), "{printed}");
    assert!(!printed.contains("71077"), "{printed}");
}
