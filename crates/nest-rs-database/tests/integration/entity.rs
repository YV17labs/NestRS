//! What `#[entity]` reads off a struct: its table, its columns and its key.

use std::net::{IpAddr, Ipv4Addr};

use nest_rs_core::Secret;
use nest_rs_database::__private::{
    Column, ColumnInfo, ColumnName, Entity, Expression, SqlType, Timestamp,
};
use nest_rs_orm_macros::{column_enum, column_group, entity};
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
        size: None,
        nullable,
        generated: false,
        stored: true,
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

#[column_enum(type = "app.stage")]
enum Stage {
    Draft,
    #[column(name = "it's late")]
    Late,
}

impl Stage {
    const FIRST: Self = Self::Draft;
}

/// A group is one value: none of its columns has a default of its own.
#[column_group]
struct Size {
    wide: i32,
    high: Option<i32>,
}

const WEIGHT: i64 = 1 << 40;
const SMALL: Size = Size {
    wide: 1,
    high: None,
};
const NIL: Uuid = Uuid::nil();
const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// A column that is no constant's runs the app's code: this one says so.
fn code() -> i32 {
    panic!("a default that is a call is not known without it")
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Parcel {
    id: Uuid,
    #[column(default = Stage::Late)]
    stage: Stage,
    #[column(default = Stage::FIRST)]
    first: Stage,
    #[column(default = -1)]
    floor: i16,
    #[column(default = -0.5)]
    tilt: f32,
    #[column(default = 1e300)]
    reach: f64,
    #[column(default = WEIGHT)]
    weight: i64,
    #[column(default = true)]
    sealed: bool,
    #[column(default = "it's \\ here")]
    note: String,
    #[column(default = NIL)]
    sender: Uuid,
    #[column(default = HERE)]
    host: IpAddr,
    #[column(default = f64::INFINITY)]
    limit: f64,
    #[column(default = Size { wide: 1, high: None })]
    size: Size,
    #[column(default = SMALL)]
    inner: Size,
    #[column(default = code())]
    rank: i32,
    #[column(default)]
    shelf: i32,
    name: String,
}

/// An entity a macro of the app's writes, its default handed over.
macro_rules! crates_of {
    ($size:expr) => {
        #[expect(dead_code, reason = "what the struct declares is read, never a row")]
        #[entity]
        struct Crate {
            id: Uuid,
            #[column(default = $size)]
            size: i32,
        }
    };
}
crates_of!(-7);

#[test]
fn a_default_that_is_a_constant_is_known_without_running_the_apps_code() {
    let parcel = Parcel::info();
    let known = parcel.columns.iter().enumerate();
    let known = known.filter_map(|(place, column)| Some((column.field, parcel.constant(place)?)));
    let expected = [
        ("stage", "'it''s late'"),
        ("first", "'draft'"),
        ("floor", "-1"),
        ("tilt", "-0.5"),
        ("reach", "1e300"),
        ("weight", "1099511627776"),
        ("sealed", "true"),
        ("note", r"E'it''s \\ here'"),
        ("sender", "'00000000-0000-0000-0000-000000000000'"),
    ];
    let expected = expected.map(|(field, sql)| (field, sql.to_owned()));
    assert_eq!(known.collect::<Vec<_>>(), expected);
    assert_eq!(Crate::info().constant(1).as_deref(), Some("-7"));
}
