//! What `#[entity]` reads off a struct: its table, its columns and its key.

use nest_rs_core::Secret;
use nest_rs_database::__private::{
    Column, ColumnInfo, ColumnName, Entity, Expression, SqlType, Timestamp,
};
use nest_rs_orm_macros::entity;
use uuid::Uuid;

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity(table = "billing.invoice")]
struct Invoice {
    #[column(key, generated)]
    pub number: i64,
    #[column(name = "ref")]
    pub reference: String,
    pub r#type: i16,
    pub paid_at: Option<Timestamp>,
    token: Secret<String>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct CountryCode {
    #[column(key)]
    code: String,
    lines: i32,
    #[column(generated)]
    folded: Option<String>,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct PostTag {
    #[column(key)]
    post_id: Uuid,
    pinned: bool,
    #[column(key)]
    tag: String,
}

/// An `Option` the macro does not see.
type Deleted = Option<Timestamp>;

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Draft {
    id: Uuid,
    deleted_at: Deleted,
}

fn column(field: &'static str, name: &'static str, sql: SqlType, nullable: bool) -> ColumnInfo {
    ColumnInfo {
        field,
        name: ColumnName::new(name),
        sql,
        nullable,
        generated: false,
        granted: false,
        filled: false,
        given: true,
    }
}

#[test]
fn an_entity_says_its_table_its_columns_and_its_key() {
    let invoice = Invoice::info();
    let number = ColumnInfo {
        generated: true,
        filled: true,
        given: false,
        ..column("number", "number", SqlType::BigInt, false)
    };
    assert_eq!(invoice.name, "Invoice");
    assert_eq!(invoice.table.to_string(), "billing.invoice");
    assert_eq!(
        invoice.columns,
        [
            number,
            column("reference", "ref", SqlType::Text, false),
            column("type", "type", SqlType::SmallInt, false),
            column("paid_at", "paid_at", SqlType::Timestamp, true),
            column("token", "token", SqlType::Text, false),
        ]
    );
    assert_eq!(invoice.key, [0]);

    let country = CountryCode::info();
    assert_eq!(country.table.to_string(), "country_code");
    assert_eq!(country.columns[1].sql, SqlType::Int);
    let folded = ColumnInfo {
        generated: true,
        filled: true,
        given: false,
        ..column("folded", "folded", SqlType::Text, true)
    };
    assert_eq!(country.columns[2], folded);
    assert_eq!(country.key, [0]);

    let tag = PostTag::info();
    assert_eq!(tag.columns[0].sql, SqlType::Uuid);
    assert_eq!(tag.columns[1].sql, SqlType::Bool);
    assert_eq!(tag.key, [0, 2]);

    let draft = Draft::info();
    let deleted_at = ColumnInfo {
        given: false,
        ..column("deleted_at", "deleted_at", SqlType::Timestamp, true)
    };
    assert_eq!(draft.columns[1], deleted_at);
    assert_eq!(draft.deleted_at, Some(1));

    let _: Expression<Invoice, i64> = Invoice::number;
    let _: Column<Invoice, i16> = Invoice::r#type;
    let _: Column<Invoice, Option<Timestamp>> = Invoice::paid_at;
    let _: Column<Invoice, Secret<String>> = Invoice::token;
    let _: Expression<CountryCode, Option<String>> = CountryCode::folded;
    let _: <Invoice as Entity>::Key = 7_i64;
    let _: <CountryCode as Entity>::Key = String::from("FR");
    let _: <PostTag as Entity>::Key = (Uuid::nil(), String::from("rust"));
    assert_eq!(format!("{:?}", Invoice::reference), r#"Column("ref")"#);
}
