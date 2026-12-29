//! The insert that meets a row: the index it names, and what it is never sent for.

use nest_rs_database::__private::{Statement, Timestamp, Value};
use nest_rs_orm::__private::{Repo, RepoInsert, unqualified};
use nest_rs_orm_macros::entity;

use crate::on_pool::OnPool as _;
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

fn post() -> RepoInsert<Post, ()> {
    Repo::unscoped().insert(NewPost {
        email: "a@b.c".into(),
        slug: "a".into(),
    })
}

/// The clause of `statement` between its row and its answer.
fn clause(statement: &Statement) -> String {
    let (_, past) = statement.text().split_once(") ON CONFLICT").expect("one");
    let (clause, _) = past.split_once(" RETURNING ").expect("an answer");
    unqualified(clause)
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
    let email = post()
        .or_existing(Post::email)
        .statement()
        .expect("nobody's rules are read");
    assert_eq!(clause(&email), format!(r#" ("email"){LIVE}"#));
    let slug = post().set(Post::org_id, 7);
    let slug = slug
        .or_existing((Post::slug, Post::org_id))
        .statement()
        .expect("nobody's rules are read");
    assert_eq!(clause(&slug), format!(r#" ("slug", "org_id"){LIVE}"#));
    let country = NewCountry {
        code: "FR".into(),
        name: "France".into(),
    };
    let code = Repo::unscoped().insert(country).or_existing(Country::code);
    assert_eq!(
        clause(&code.statement().expect("nobody's rules are read")),
        r#" ("code") DO NOTHING"#
    );
    assert_eq!(refused(&email).or(refused(&slug)), None);
}

/// `excluded` is the row the insert gives, its defaults the database's; `old`, none where it was
/// inserted.
#[test]
fn an_upsert_is_one_statement_whatever_it_sets() {
    const LIVE: &str = r#" ("email") WHERE t1."deleted_at" IS NULL DO "#;
    // Another index, of every row, may find a deleted one.
    const MET: &str = r#" WHERE t1."deleted_at" IS NULL"#;
    let met = || post().set(Post::org_id, 7).or_update(Post::email);
    let given = met().statement().expect("nobody's rules are read");
    let set = r#"UPDATE SET "org_id" = excluded."org_id", "slug" = excluded."slug""#;
    assert_eq!(clause(&given), format!("{LIVE}{set}{MET}"));
    assert!(given.text().ends_with(r#", old."id" IS NULL"#));

    let said = met().set(Post::ratio, Post::ratio + Post::ratio.given());
    let set = r#"UPDATE SET "ratio" = (t1."ratio" + (excluded."ratio"))"#;
    assert_eq!(
        clause(&said.statement().expect("nobody's rules are read")),
        format!("{LIVE}{set}{MET}")
    );

    let nothing = met()
        .set_if_some(Post::slug, None::<String>)
        .statement()
        .expect("nobody's rules are read");
    assert_eq!(clause(&nothing), format!("{LIVE}NOTHING"));
}

#[test]
fn a_row_is_met_by_what_no_two_hold_alike_and_the_insert_gives() {
    let slug = post()
        .or_existing(Post::slug)
        .statement()
        .expect("nobody's rules are read");
    let why = refused(&slug).expect("two rows may hold one slug");
    assert!(why.contains("names none of them"), "{why}");
    let left = post()
        .or_existing((Post::org_id, Post::slug))
        .statement()
        .expect("nobody's rules are read");
    let why = refused(&left).expect("the database gives the organisation");
    assert!(why.contains("give it with `.set`"), "{why}");
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity(unique(code, slug))]
struct Coupon {
    id: i64,
    #[column(unique)]
    code: Option<String>,
    slug: String,
}

/// No index holds it once, but one of `NULLS NOT DISTINCT`, which no entity says.
#[tokio::test]
async fn a_key_holding_a_null_is_refused_before_anything_is_sent() {
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    let coupon = |code: Option<&str>| {
        let code = code.map(Into::into);
        Repo::<Coupon>::unscoped().insert(NewCoupon {
            code,
            slug: "a".into(),
        })
    };
    let both = (Coupon::slug, Coupon::code);
    for refused in [
        coupon(None)
            .or_existing(Coupon::code)
            .run(&pool)
            .await
            .map(drop),
        coupon(None)
            .or_update(Coupon::code)
            .run(&pool)
            .await
            .map(drop),
        coupon(None).or_existing(both).run(&pool).await.map(drop),
        coupon(Some("a"))
            .set(Coupon::code, None)
            .or_update(both)
            .run(&pool)
            .await
            .map(drop),
    ] {
        let refused = refused.expect_err("it meets no row").to_string();
        assert!(
            refused.starts_with("`Coupon.code` is not written: a null meets no row"),
            "{refused}"
        );
    }
    let given = coupon(Some("a")).or_existing(both).statement();
    assert_eq!(refused(&given.expect("nobody's rules are read")), None);
}

/// No index of the live rows holds it: it would be inserted again at each call.
#[test]
fn a_row_inserted_deleted_meets_none() {
    let deleted = |at: Option<Timestamp>| post().set(Post::deleted_at, at);
    let since = || deleted(Some(Timestamp::now()));
    for met in [
        since().or_existing(Post::email).statement(),
        since().or_update(Post::email).statement(),
    ] {
        let met = met.expect("nobody's rules are read");
        let why = refused(&met).expect("it meets no row");
        assert!(why.contains("insert it alone"), "{why}");
    }
    for sent in [
        deleted(None).or_existing(Post::email).statement(),
        since().statement(),
    ] {
        assert_eq!(refused(&sent.expect("nobody's rules are read")), None);
    }
}

/// Refused on the day a row is met, it would pass every test that meets none.
#[tokio::test]
async fn what_an_upsert_sets_is_refused_before_a_row_is_met() {
    let peer = PostgresPeer::start().await;
    let pool = peer.pool();
    let met = || post().or_update(Post::email);
    for (met, said) in [
        (
            met().set(Post::slug, "a\0"),
            "`Post.slug` is not written: a text holds a NUL",
        ),
        (
            met().set(Post::ratio, f64::NAN),
            "`Post.ratio` is not written: a number is a NaN",
        ),
    ] {
        let refused = met.run(&pool).await.map(drop);
        let refused = refused.expect_err(said).to_string();
        assert!(refused.starts_with(said), "{refused}");
    }
}
