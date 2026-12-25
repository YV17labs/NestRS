//! A type of the app's in a column: compared as what it is stored as, and parsed wherever
//! it is read.

use nest_rs_core::Secret;
use nest_rs_database::__private::{BelongsTo, Condition, Entity, SqlType, Value};
use nest_rs_orm::__private::{Repo, unqualified};
use nest_rs_orm_macros::{column_group, column_type, entity};
use uuid::Uuid;

#[derive(PartialEq)]
#[column_type(String)]
struct Email(String);

impl TryFrom<String> for Email {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let held = text.contains('@').then(|| Self(text.clone()));
        held.ok_or_else(|| format!("{text:?} has no @"))
    }
}

/// Another crate's key, kept in a `uuid`.
#[derive(Clone, Debug)]
struct Ulid(u128);

impl From<Uuid> for Ulid {
    fn from(id: Uuid) -> Self {
        Self(id.as_u128())
    }
}

impl From<Ulid> for Uuid {
    fn from(id: Ulid) -> Self {
        Self::from_u128(id.0)
    }
}

#[column_type(Uuid)]
struct TicketId(Ulid);

#[column_type(Vec<String>)]
struct Labels(Vec<String>);

impl TryFrom<Vec<String>> for Labels {
    type Error = &'static str;

    fn try_from(labels: Vec<String>) -> Result<Self, &'static str> {
        let held = (labels.len() <= 3).then_some(Self(labels));
        held.ok_or("three labels at most")
    }
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Ticket {
    id: TicketId,
    email: Email,
    labels: Labels,
}

#[expect(dead_code, reason = "what the struct declares is read, never a row")]
#[entity]
struct Reply {
    id: i64,
    ticket_id: TicketId,
    ticket: BelongsTo<Ticket>,
}

fn email(text: &str) -> Email {
    text.to_owned().try_into().expect(text)
}

#[test]
fn a_type_of_the_app_s_is_compared_as_what_it_is_stored_as() {
    let id = Uuid::from_u128(7);
    let text = |text: &str| vec![Value::Text(text.into())];
    let labels = || vec![Value::List(&SqlType::Text, text("a"))];
    let conditions: [(Condition<Ticket>, &str, Vec<Value>); 6] = [
        (
            Ticket::email.eq(email("a@b.c")),
            r#"t1."email" = $1::text"#,
            text("a@b.c"),
        ),
        (
            Ticket::email.ends_with("@b.c"),
            r#"t1."email" ~~ $1::text"#,
            text("%@b.c"),
        ),
        (
            Ticket::email.ignore_case().eq(email("A@b.c")),
            r#"lower(t1."email") = lower($1::text)"#,
            text("A@b.c"),
        ),
        (
            Ticket::id.eq(TicketId::from(id)),
            r#"t1."id" = $1::uuid"#,
            vec![Value::Uuid(id)],
        ),
        (
            Ticket::labels.contains("a"),
            r#"(t1."labels" @> ($1::text[]))"#,
            labels(),
        ),
        (
            Ticket::labels.contains_all(["a"]),
            r#"(t1."labels" @> ($1::text[]))"#,
            labels(),
        ),
    ];
    for (condition, operand, values) in conditions {
        let statement = Repo::unscoped().filter(condition).statement().unwrap();
        let text = unqualified(statement.text());
        let (_, written) = text.split_once(" WHERE ").expect("a filter");
        assert_eq!((written, statement.values()), (operand, &*values));
    }
    assert_eq!(Reply::info().relations[0].key, 1);
}

#[test]
fn it_is_parsed_in_a_body_and_its_refusal_repeats_nothing() {
    let json = serde_json::to_string(&email("a@b.c")).expect("a text");
    assert_eq!(json, r#""a@b.c""#);
    let read = serde_json::from_str::<Email>(&json);
    assert!(read.expect("an email") == email("a@b.c"));
    let refused = serde_json::from_str::<Email>(r#""71077""#).expect_err("no email");
    assert_eq!(refused.to_string(), "this is no `Email`");
}

#[column_type(Secret<String>)]
struct ApiKey(String);

impl From<Secret<String>> for ApiKey {
    fn from(key: Secret<String>) -> Self {
        Self(key.expose_secret().clone())
    }
}

impl From<ApiKey> for Secret<String> {
    fn from(key: ApiKey) -> Self {
        Self::new(key.0)
    }
}

#[column_group]
struct Access {
    key: ApiKey,
}

#[expect(dead_code, reason = "it is printed, and no field of it read alone")]
#[entity]
struct Client {
    id: i64,
    key: ApiKey,
    past: Vec<ApiKey>,
    access: Access,
}

#[test]
fn one_stored_as_a_secret_is_printed_and_said_as_one() {
    let key = || ApiKey("k3y".into());
    let client = Client {
        id: 1,
        key: key(),
        past: vec![key()],
        access: Access { key: key() },
    };
    let printed = format!("{client:?}");
    assert_eq!(
        printed.matches("ApiKey(<redacted>)").count(),
        3,
        "{printed}"
    );
    assert!(!printed.contains("k3y"), "{printed}");
    let said = serde_json::to_string(&key()).expect("a text");
    assert_eq!(said, r#""<redacted>""#);
}
