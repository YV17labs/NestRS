//! What a place in a document is asked, as the statement writes it.

use nest_rs_database::__private::{Condition, Json, Select, Value};
use nest_rs_orm_macros::entity;

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct User {
    id: i64,
    preferences: Json<serde_json::Value>,
}

#[test]
fn a_path_is_bound_and_never_written() {
    let json = |text: &str| Value::Json(Some(text.into()));
    let text = |text: &str| Value::Text(text.into());
    let holds = r#"(t1."preferences" @> ($1::jsonb))"#;
    let past = r#"(jsonb_path_exists(t1."preferences", ($1::text)::jsonpath, ($2::jsonb)))"#;
    let len = r#"(jsonb_path_query_first(t1."preferences", ($1::text)::jsonpath, '{}', true)::integer) > $2::integer"#;
    let path = |keys| User::preferences.path(keys);
    let conditions: [(Condition<User>, &str, Vec<Value>); 8] = [
        (
            path("theme").eq("dark"),
            holds,
            vec![json(r#"{"theme":"dark"}"#)],
        ),
        (
            path("notifications.email").eq(true),
            holds,
            vec![json(r#"{"notifications":{"email":true}}"#)],
        ),
        (
            User::preferences.path(["a.b", "c"]).eq(1),
            holds,
            vec![json(r#"{"a.b":{"c":1}}"#)],
        ),
        (
            path("languages").contains("fr"),
            holds,
            vec![json(r#"{"languages":["fr"]}"#)],
        ),
        (
            path("retries").gt(3),
            past,
            vec![text(r#"strict $ ? (@."retries" > $v)"#), json(r#"{"v":3}"#)],
        ),
        (
            path(r#"a" > 0 || "b"#).lte(3),
            past,
            vec![
                text(r#"strict $ ? (@."a\" > 0 || \"b" <= $v)"#),
                json(r#"{"v":3}"#),
            ],
        ),
        (
            path("languages").len().gt(1),
            len,
            vec![text(r#"strict $."languages".size()"#), Value::Int(1)],
        ),
        (
            User::preferences.has_key("theme"),
            r#"(t1."preferences" ? ($1::text))"#,
            vec![text("theme")],
        ),
    ];
    for (condition, operand, values) in conditions {
        let statement = Select::unscoped().filter(condition).statement();
        let (_, written) = statement.text().split_once(" WHERE ").expect("a filter");
        assert_eq!((written, statement.values()), (operand, &*values));
    }
}
