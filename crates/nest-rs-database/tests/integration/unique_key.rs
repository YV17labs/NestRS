//! The insert that meets a row: the index it names, and what it is never sent for.

use nest_rs_database::__private::{Insert, Statement, Timestamp, Value};
use nest_rs_orm_macros::entity;

use crate::postgres_peer::PostgresPeer;

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(unique(org_id, slug))]
struct Post {
    id: i64,
    #[column(unique)]
    email: String,
    #[column(default)]
    org_id: i64,
    slug: String,
    #[column(default)]
    ratio: f64,
    deleted_at: Option<Timestamp>,
}

#[entity]
struct Country {
    #[column(key)]
    code: String,
    name: String,
}

fn post() -> Insert<Post> {
    Insert::unscoped(NewPost {
        email: "a@b.c".into(),
        slug: "a".into(),
    })
}

/// The clause of `statement` between its row and its answer.
fn clause(statement: &Statement) -> &str {
    let (_, past) = statement.text().split_once(") ON CONFLICT").expect("one");
    let (clause, _) = past.split_once(" RETURNING ").expect("an answer");
    clause
}

/// Why `statement` is never sent.
fn refused(statement: &Statement) -> Option<&'static str> {
    statement.values().iter().find_map(|value| match value {
        Value::Refused(_, why) => Some(*why),
        _ => None,
    })
}

#[test]
fn the_index_named_is_the_one_of_the_live_rows() {
    const LIVE: &str = r#" WHERE t1."deleted_at" IS NULL DO NOTHING"#;
    let email = post().or_existing(Post::email).statement();
    assert_eq!(clause(&email), format!(r#" ("email"){LIVE}"#));
    let given = || post().set(Post::org_id, 7);
    let slug = given().or_update((Post::slug, Post::org_id)).statement();
    assert_eq!(clause(&slug), format!(r#" ("slug", "org_id"){LIVE}"#));
    let country = NewCountry {
        code: "FR".into(),
        name: "France".into(),
    };
    let code = Insert::unscoped(country).or_existing(Country::code);
    assert_eq!(clause(&code.statement()), r#" ("code") DO NOTHING"#);
    assert_eq!(refused(&email).or(refused(&slug)), None);
}

#[test]
fn a_row_is_met_by_what_no_two_hold_alike_and_the_insert_gives() {
    let slug = post().or_existing(Post::slug).statement();
    let why = refused(&slug).expect("two rows may hold one slug");
    assert!(why.contains("names none of them"), "{why}");
    let left = post().or_existing((Post::org_id, Post::slug)).statement();
    let why = refused(&left).expect("the database gives the organisation");
    assert!(why.contains("give it with `.set`"), "{why}");
}

/// Refused on the day a row is met, it would pass every test that meets none.
#[tokio::test]
async fn what_an_update_sets_is_refused_before_a_row_is_met() {
    let peer = PostgresPeer::start().await;
    let mut lease = peer.pool().lease().await.expect("a connection");
    let met = || post().or_update(Post::email);
    for (met, said) in [
        (
            met().set(Post::org_id, Post::org_id.given()),
            "`Post.org_id` is not written: `.given()`",
        ),
        (
            met().set(Post::slug, "a\0"),
            "`Post.slug` is not written: a text holds a NUL",
        ),
        (
            met().set(Post::ratio, f64::NAN),
            "`Post.ratio` is not written: a number is a NaN",
        ),
    ] {
        let refused = met.run(&mut lease).await.map(drop);
        let refused = refused.expect_err(said).to_string();
        assert!(refused.starts_with(said), "{refused}");
    }
}
