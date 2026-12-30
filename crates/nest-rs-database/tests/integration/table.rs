//! The statement a select writes: its text, and the values bound beside it.

use nest_rs_database::__private::{Timestamp, Value};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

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
