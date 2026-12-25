//! The statement an update writes: what is set, by a value or computed, on the one live row.

use nest_rs_database::__private::{Json, SqlType, Statement, Timestamp, Value};
use nest_rs_orm::__private::{Repo, RepoUpdate, Set, unqualified};
use nest_rs_orm_macros::{column_group, entity, expression};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Preferences {
    theme: String,
}

#[column_group]
struct Address {
    street: String,
    city: String,
}

#[column_group]
struct Quota {
    used: i64,
    limit: i64,
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Post {
    id: i64,
    title: String,
    nick: Option<String>,
    views: i64,
    labels: Vec<String>,
    preferences: Option<Json<Preferences>>,
    billing: Option<Address>,
    quota: Option<Quota>,
    spent: Option<Quota>,
    updated_at: Timestamp,
    deleted_at: Option<Timestamp>,
}

const LIVE: &str = r#" WHERE t1."deleted_at" IS NULL AND t1."id" = $"#;

/// The statement an update sends.
trait Sent {
    fn sent(self) -> Statement;
}

impl Sent for RepoUpdate<Post, Set> {
    fn sent(self) -> Statement {
        let sent = self.statement().expect("nobody's rules are read");
        sent.expect("every live row is reached")
    }
}

/// What `statement` sets, and the values it binds, its stamp and its key left out.
fn set(statement: &Statement) -> (String, &[Value]) {
    let text = unqualified(statement.text());
    let (head, _) = text.split_once(" RETURNING ").expect("a row");
    let (set, _) = head.split_once(LIVE).expect("the one live row");
    let set = set.strip_prefix(r#"UPDATE "post" AS t1 SET "#);
    let (set, _) = set
        .expect("an update")
        .rsplit_once(r#", "updated_at" = $"#)
        .expect("a stamp");
    let [values @ .., Value::Timestamp(_), Value::BigInt(7)] = statement.values() else {
        panic!("a stamp and a key: {:?}", statement.values());
    };
    (set.to_owned(), values)
}

#[test]
fn a_column_becomes_a_value_or_what_the_database_computes() {
    let post = || Repo::<Post>::unscoped().update(7);
    let text = |text: &str| Value::Text(text.into());
    let json = |text: &str| Value::Json(text.into());
    for (update, written, values) in [
        (
            post().set(Post::title, "A").set(Post::title, "B"),
            r#""title" = $1::text"#,
            vec![text("B")],
        ),
        (
            post()
                .set(Post::nick, None)
                .set(Post::title, String::from("A")),
            r#""title" = $1::text, "nick" = $2::text"#,
            vec![text("A"), Value::Null(SqlType::Text)],
        ),
        (
            post().set(Post::nick, Post::title),
            r#""nick" = t1."title""#,
            vec![],
        ),
        (
            post().set(Post::views, Post::views * 2 + 1),
            r#""views" = ((t1."views" * ($1::bigint)) + ($2::bigint))"#,
            vec![Value::BigInt(2), Value::BigInt(1)],
        ),
        (
            post().set(
                Post::views,
                expression!("greatest({Post::views}, {7_i64})" as i64),
            ),
            r#""views" = (greatest(t1."views", ($1::bigint)))"#,
            vec![Value::BigInt(7)],
        ),
        (
            post().set(Post::labels, Post::labels.append("orm")),
            r#""labels" = (array_append(t1."labels", ($1::text)))"#,
            vec![text("orm")],
        ),
        (
            post()
                .set(Post::preferences.path("theme"), "dark")
                .set(Post::preferences.path(["a.b", "c"]), true),
            r#""preferences"[$1::text] = (CASE WHEN coalesce(t1."preferences" #> ($2::text[]), 'null') = 'null' THEN '{}' ELSE t1."preferences" #> ($3::text[]) END), "preferences"[$4::text] = $5::jsonb, "preferences"[$6::text][$7::text] = $8::jsonb"#,
            vec![
                text("a.b"),
                Value::List(&SqlType::Text, vec![text("a.b")]),
                Value::List(&SqlType::Text, vec![text("a.b")]),
                text("theme"),
                json(r#""dark""#),
                text("a.b"),
                text("c"),
                json("true"),
            ],
        ),
        (
            post().set(Post::billing.city, "Lyon"),
            r#""billing_city" = $1::text"#,
            vec![text("Lyon")],
        ),
        (
            post().set(Post::views, 10 - Post::views * 2),
            r#""views" = (($1::bigint) - (t1."views" * ($2::bigint)))"#,
            vec![Value::BigInt(10), Value::BigInt(2)],
        ),
        (
            post().set(Post::quota.used, (Post::quota.used + 1) * Post::views),
            r#""quota_used" = ((t1."quota_used" + ($1::bigint)) * t1."views")"#,
            vec![Value::BigInt(1)],
        ),
    ] {
        let update = update.sent();
        assert_eq!(set(&update), (written.to_owned(), &*values));
    }
}

#[test]
fn an_update_nothing_is_set_on_reads_the_row_and_stamps_nothing() {
    let absent = Repo::<Post>::unscoped()
        .update(7)
        .set_if_some(Post::title, None::<String>);
    let read = absent.sent();
    assert!(read.text().starts_with("SELECT "), "{}", read.text());
    assert!(unqualified(read.text()).ends_with(&format!("{LIVE}1::bigint")));
    assert_eq!(read.values(), [Value::BigInt(7)]);
}

#[test]
fn a_document_is_set_whole_or_by_its_places() {
    let whole = Json(Preferences {
        theme: "dark".into(),
    });
    let post = Repo::<Post>::unscoped()
        .update(7)
        .set(Post::preferences.path("theme"), "light");
    let whole = post.set(Post::preferences, whole);
    let both = whole.set(Post::preferences.path("theme"), "light").sent();
    let (written, values) = set(&both);
    assert_eq!(
        written,
        r#""preferences" = $1::jsonb, "preferences"[$2::text] = $3::jsonb"#
    );
    assert!(matches!(values[2], Value::Refused(_, why) if why.contains("write one of the two")));
}

/// The other group missing, this one would lose one of its members, or all it has.
#[test]
fn a_member_of_an_optional_group_is_computed_from_its_own_group_and_no_other() {
    let sibling = Repo::<Post>::unscoped()
        .update(7)
        .set(Post::quota.used, Post::quota.limit - 1);
    let sibling = sibling.sent();
    let computed = r#""quota_used" = (t1."quota_limit" - ($1::bigint))"#;
    let set_to = [Value::BigInt(1)];
    assert_eq!(set(&sibling), (computed.to_owned(), &set_to[..]));
    let elsewhere = Repo::<Post>::unscoped()
        .update(7)
        .set(Post::quota.used, Post::spent.used + 1);
    let elsewhere = elsewhere.sent();
    let (_, values) = set(&elsewhere);
    assert!(
        matches!(values, [Value::Refused(_, why)] if why.contains("computed from its own group"))
    );
}
