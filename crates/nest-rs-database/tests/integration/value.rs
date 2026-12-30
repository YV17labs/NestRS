//! A value whose column's type the database does not own, and an array of any one value.

use nest_rs_core::{Secret, wire_enum};
use nest_rs_database::__private::{Condition, Scalar, SqlType, Value};
use nest_rs_orm::__private::{Repo, unqualified};
use nest_rs_orm_macros::{column_enum, column_type, entity};

#[column_enum(type = "desk.status")]
enum Status {
    Open,
    #[column(name = "in-review")]
    InReview,
    Closed,
}

/// Said in a body too, by the decorator below.
#[column_enum]
#[wire_enum]
enum Kind {
    Question,
    BugReport,
}

/// The two decorators the other way.
#[wire_enum]
#[column_enum]
enum Origin {
    Web,
    #[column(name = "e-mail")]
    Email,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Ticket {
    id: i64,
    status: Status,
    kind: Kind,
    origin: Origin,
    past: Vec<Status>,
}

#[test]
fn an_enum_is_its_labels_and_crosses_as_a_text() {
    const STATUS: SqlType = SqlType::Enum("desk.status", &["open", "in-review", "closed"]);
    let label = |label| Value::Label(STATUS, label);
    let conditions: [(Condition<Ticket>, &str, Value); 5] = [
        (
            Ticket::status.eq(Status::InReview),
            r#"t1."status" = $1::text::"desk"."status""#,
            label("in-review"),
        ),
        (
            Ticket::status.is_in([Status::Open, Status::Closed]),
            r#"t1."status" = ANY($1::text[]::"desk"."status"[])"#,
            Value::List(&STATUS, vec![label("open"), label("closed")]),
        ),
        (
            Ticket::kind.eq(Kind::BugReport),
            r#"t1."kind" = $1::text"#,
            Value::Label(SqlType::Text, "bug_report"),
        ),
        (
            Ticket::origin.ne(Origin::Email),
            r#"t1."origin" <> $1::text"#,
            Value::Label(SqlType::Text, "e-mail"),
        ),
        (
            Ticket::past.contains(Status::Open),
            r#"(t1."past" @> ($1::text[]::"desk"."status"[]))"#,
            Value::List(&STATUS, vec![label("open")]),
        ),
    ];
    for (condition, operand, value) in conditions {
        let statement = Repo::unscoped().filter(condition).statement().unwrap();
        let text = unqualified(statement.text());
        let (head, written) = text.split_once(" WHERE ").expect("a filter");
        assert_eq!(
            head,
            r#"SELECT t1."id", COALESCE(t1."status", NULL::"desk"."status")::text, t1."kind", t1."origin", COALESCE(t1."past", NULL::"desk"."status"[])::text[] FROM "ticket" AS t1"#
        );
        assert_eq!((written, statement.values()), (operand, &[value][..]));
    }
    let said = Ticket::status.in_order_of([Status::Closed, Status::Open]);
    let statement = Repo::unscoped().order_by(said).statement().unwrap();
    let text = unqualified(statement.text());
    let (_, order) = text.split_once(" ORDER BY ").expect("an order");
    let place = r#"array_position($1::text[]::"desk"."status"[], t1."status")"#;
    assert!(order.starts_with(place), "{order}");

    let read = |label: &str| Status::from_value(Value::Text(label.into()));
    assert_eq!(read("in-review"), Ok(Status::InReview));
    assert_eq!(read("InReview"), Err("one that is no `Status`".into()));
}

#[derive(PartialEq)]
#[column_type(String)]
struct Email(String);

impl TryFrom<String> for Email {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let held = text.contains('@').then_some(Self(text));
        held.ok_or("an email has an @")
    }
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct User {
    id: i64,
    backup_codes: Vec<Secret<String>>,
    digests: Vec<Vec<u8>>,
    emails: Vec<Email>,
}

#[test]
fn an_array_holds_a_secret_bytes_or_a_type_of_the_app_s() {
    let email = |text: &str| Email(text.into());
    let texts = |texts: &[&str]| {
        let texts = texts.iter().map(|text| Value::Text((*text).into()));
        Value::List(&SqlType::Text, texts.collect())
    };
    let bytes = |held: &[&[u8]]| {
        let held = held.iter().map(|held| Value::Bytes(held.to_vec()));
        Value::List(&SqlType::Bytes, held.collect())
    };
    let conditions: [(Condition<User>, &str, Value); 4] = [
        (
            User::backup_codes.contains(Secret::from("k3y")),
            r#"(t1."backup_codes" @> ($1::text[]))"#,
            texts(&["k3y"]),
        ),
        (
            User::digests.contains(vec![0, 255]),
            r#"(t1."digests" @> ($1::bytea[]))"#,
            bytes(&[&[0, 255]]),
        ),
        (
            User::digests.eq(vec![vec![0], vec![]]),
            r#"t1."digests" = $1::bytea[]"#,
            bytes(&[&[0], &[]]),
        ),
        (
            User::emails.overlaps([email("a@b"), email("c@d")]),
            r#"(t1."emails" && ($1::text[]))"#,
            texts(&["a@b", "c@d"]),
        ),
    ];
    for (condition, operand, value) in conditions {
        let statement = Repo::unscoped().filter(condition).statement().unwrap();
        let text = unqualified(statement.text());
        let (_, written) = text.split_once(" WHERE ").expect("a filter");
        assert_eq!((written, statement.values()), (operand, &[value][..]));
    }

    let read = <Vec<Vec<u8>>>::from_value(bytes(&[&[0], &[]]));
    assert_eq!(read, Ok(vec![vec![0], vec![]]));
    let read = <Vec<Email>>::from_value(texts(&["a@b", "71077"]));
    assert_eq!(read, Err("one that is no `Email`".into()));
}
