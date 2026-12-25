//! What a place in a document is asked, as the statement writes it.

use std::collections::BTreeMap;

use nest_rs_core::Secret;
use nest_rs_database::__private::{Condition, Json, SqlType, Value};
use nest_rs_orm::__private::{Repo, unqualified};
use nest_rs_orm_macros::{column_type, condition, entity};
use serde::{Deserialize, Serialize};

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct User {
    id: i64,
    preferences: Json<serde_json::Value>,
    settings: Option<Json<serde_json::Value>>,
}

#[test]
fn a_path_is_bound_and_never_written() {
    let json = |text: &str| Value::Json(text.into());
    let text = |text: &str| Value::Text(text.into());
    let holds = r#"(t1."preferences" @> ($1::jsonb))"#;
    let past = r#"(jsonb_path_exists(t1."preferences", ($1::text)::jsonpath, ($2::jsonb)))"#;
    let len = r#"(jsonb_path_query_first(t1."preferences", ($1::text)::jsonpath, '{}', true)::integer) > $2::integer"#;
    let word: &&str = &["dark"][0];
    let path = |keys| User::preferences.path(keys);
    let conditions: [(Condition<User>, &str, Vec<Value>); 13] = [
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
            path("ratio").eq(0.1_f32),
            holds,
            vec![json(r#"{"ratio":0.1}"#)],
        ),
        (
            path("theme").eq(word),
            holds,
            vec![json(r#"{"theme":"dark"}"#)],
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
            r#"(t1."preferences" ? ($1::text) AND jsonb_typeof(t1."preferences") = 'object')"#,
            vec![text("theme")],
        ),
        (
            User::settings.path("theme").eq("dark"),
            r#"((t1."settings" @> ($1::jsonb)) AND t1."settings" IS NOT NULL)"#,
            vec![json(r#"{"theme":"dark"}"#)],
        ),
        (
            User::settings.path("retries").gt(3),
            r#"((jsonb_path_exists(t1."settings", ($1::text)::jsonpath, ($2::jsonb))) AND t1."settings" IS NOT NULL)"#,
            vec![text(r#"strict $ ? (@."retries" > $v)"#), json(r#"{"v":3}"#)],
        ),
        (
            User::settings.has_key("theme"),
            r#"((t1."settings" ? ($1::text) AND jsonb_typeof(t1."settings") = 'object') AND t1."settings" IS NOT NULL)"#,
            vec![text("theme")],
        ),
    ];
    for (condition, operand, values) in conditions {
        let statement = Repo::unscoped().filter(condition).statement().unwrap();
        let text = unqualified(statement.text());
        let (_, written) = text.split_once(" WHERE ").expect("a filter");
        assert_eq!((written, statement.values()), (operand, &*values));
    }
}

#[derive(Clone, Serialize, Deserialize)]
enum Measure {
    None,
    One(f64),
    Two(f32, f32),
    Between { low: f64, high: Option<f64> },
}

#[derive(Clone, Serialize, Deserialize)]
struct Sensor {
    last: BTreeMap<String, Vec<Measure>>,
    pair: (Option<i64>, f64),
}

#[test]
fn what_a_document_could_not_give_back_is_refused_wherever_it_stands() {
    let sensor = |measure, second| {
        let last = BTreeMap::from([("null".into(), vec![Measure::None, measure])]);
        let pair = (None, second);
        Json(Sensor { last, pair })
    };
    let within = |held: Json<Sensor>| condition!("{User::preferences} @> {held}");
    let path = || User::preferences.path("ratio");
    let nested = |levels| {
        let whole = "[".repeat(levels) + &"]".repeat(levels);
        // serde_json reads none past 127 levels, so they are built.
        let held = (1..levels).fold(serde_json::json!([]), |held, _| serde_json::json!([held]));
        assert_eq!(held.to_string(), whole);
        let held = Json(held);
        condition!("{User::preferences} @> {held}")
    };
    let conditions: [(Condition<User>, bool); 13] = [
        (nested(127), true),
        (nested(128), false),
        (path().eq(f64::NAN), false),
        (path().contains(f64::NEG_INFINITY), false),
        (path().lt(f64::INFINITY), false),
        (path().eq("null"), true),
        (within(sensor(Measure::One(1.0), 1.0)), true),
        (within(sensor(Measure::Two(1.0, 2.0), 1.0)), true),
        (within(sensor(Measure::One(1.0), f64::NAN)), false),
        (within(sensor(Measure::One(f64::INFINITY), 1.0)), false),
        (within(sensor(Measure::Two(1.0, f32::NAN), 1.0)), false),
        (
            within(sensor(
                Measure::Between {
                    low: 0.0,
                    high: None,
                },
                1.0,
            )),
            true,
        ),
        (
            within(sensor(
                Measure::Between {
                    low: 0.0,
                    high: Some(f64::NAN),
                },
                1.0,
            )),
            false,
        ),
    ];
    for (place, (condition, has_one)) in conditions.into_iter().enumerate() {
        let statement = Repo::unscoped().filter(condition).statement().unwrap();
        let written = statement.values().last();
        let sent = matches!(written, Some(Value::Json(_)));
        let refused = matches!(written, Some(Value::Refused(SqlType::Json, _)));
        assert_eq!((sent, refused), (has_one, !has_one), "condition {place}");
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Webhook {
    url: String,
    key: Option<Secret<String>>,
}

#[column_type(Json<Webhook>)]
struct Hook(Json<Webhook>);

impl From<Json<Webhook>> for Hook {
    fn from(webhook: Json<Webhook>) -> Self {
        Self(webhook)
    }
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Account {
    id: i64,
    hook: Hook,
}

#[test]
fn a_type_stored_as_a_document_is_asked_through_its_paths() {
    let conditions: [(Condition<Account>, &str, Value); 2] = [
        (
            Account::hook.path("url").eq("x"),
            r#"(t1."hook" @> ($1::jsonb))"#,
            Value::Json(r#"{"url":"x"}"#.into()),
        ),
        (
            Account::hook.has_key("url"),
            r#"(t1."hook" ? ($1::text) AND jsonb_typeof(t1."hook") = 'object')"#,
            Value::Text("url".into()),
        ),
    ];
    for (condition, operand, value) in conditions {
        let statement = Repo::unscoped().filter(condition).statement().unwrap();
        let text = unqualified(statement.text());
        let (_, written) = text.split_once(" WHERE ").expect("a filter");
        assert_eq!((written, statement.values()), (operand, &[value][..]));
    }
}

#[test]
fn a_secret_is_refused_whichever_way_its_document_is_bound() {
    let bound = |key: Option<&str>| {
        let url = "x".into();
        let key = key.map(Secret::from);
        let document = Json(Webhook { url, key });
        let hook = Hook::from(document.clone());
        let some_document = Some(document.clone());
        let some_hook = Some(hook.clone());
        let conditions: [(&str, Condition<Account>); 4] = [
            ("a document", condition!("{Account::hook} @> {document}")),
            (
                "a type stored as one",
                condition!("{Account::hook} @> {hook}"),
            ),
            (
                "an `Option` of a document",
                condition!("{Account::hook} @> {some_document}"),
            ),
            (
                "an `Option` of a type stored as one",
                condition!("{Account::hook} @> {some_hook}"),
            ),
        ];
        conditions.map(|(way, condition)| {
            let statement = Repo::unscoped().filter(condition).statement().unwrap();
            (way, statement.values()[0].clone())
        })
    };
    for (way, written) in bound(Some("k3y")) {
        let Value::Refused(SqlType::Json, refused) = written else {
            panic!("{way} is sent");
        };
        assert!(refused.contains("holds a `Secret`"), "{way}: {refused}");
    }
    for (way, written) in bound(None) {
        let whole = r#"{"url":"x","key":null}"#;
        assert_eq!(written, Value::Json(whole.into()), "{way}");
    }
}
