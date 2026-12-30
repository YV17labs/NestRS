//! A row changed on a real server: what each word computes, and what is answered.

use nest_rs_database::__private::{Entity as _, Json};
use nest_rs_orm::__private::{Repo, RepoError};
use nest_rs_orm_macros::entity;
use serde_json::json;
use uuid::Uuid;

use crate::harness::{Address, NewPost, OnLease as _, Post, Preferences, define, new, posts};
use crate::on_pool::OnPool as _;

fn preferring(theme: &str, retries: u8) -> Option<Json<Preferences>> {
    let theme = theme.into();
    Some(Json(Preferences { theme, retries }))
}

#[tokio::test]
async fn an_update_answers_the_live_row_as_it_leaves_it() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    let row = Repo::unscoped()
        .insert(new("a"))
        .run(&pool)
        .await
        .expect("a row");
    let post = || Repo::<Post>::unscoped().update(row.id);

    let nice = || Address {
        street: "1 rue".into(),
        city: "Nice".into(),
    };
    let changed = post()
        .set(Post::votes, Post::votes + 3)
        .set(Post::title, Post::slug)
        .set(Post::labels, Post::labels.append("orm"))
        // Under a null document, and beside what the first of the two leaves.
        .set(Post::preferences.path("theme"), "dark")
        .set(Post::preferences.path("retries"), 2)
        .set(Post::billing, nice())
        .run(&pool)
        .await;
    let changed = changed.expect("the live row");
    let expected = Post {
        votes: 3,
        title: "a".into(),
        labels: Some(vec!["orm".into()]),
        preferences: preferring("dark", 2),
        billing: Some(nice()),
        updated_at: changed.updated_at,
        ..row.clone()
    };
    assert_eq!(changed, expected);
    assert!(changed.updated_at > row.updated_at);

    let moved = post().set(Post::billing.city, "Lyon").run(&pool).await;
    let moved = moved.expect("the live row");
    assert_eq!(moved.billing.map(|at| at.city), Some("Lyon".into()));
    let lowered = || post().set(Post::billing.city, Post::billing.city.ignore_case());
    let moved = lowered().run(&pool).await.expect("the live row");
    assert_eq!(moved.billing.map(|at| at.city), Some("lyon".into()));
    let emptied = post().set(Post::billing, None).run(&pool).await;
    let emptied = emptied.expect("the live row");
    assert_eq!(emptied.billing, None);
    let emptied = lowered().run(&pool).await.expect("the live row");
    assert_eq!(emptied.billing, None, "a missing group stays one");

    let still = post().set_if_some(Post::title, None::<String>).run(&pool);
    assert_eq!(still.await.expect("it reads"), emptied);

    let nobody = Repo::<Post>::unscoped()
        .update(Uuid::now_v7())
        .set(Post::votes, 1);
    let none = nobody.run(&pool).await;
    assert!(matches!(none, Err(RepoError::NotFound)), "{none:?}");
    define(lease, "UPDATE post SET deleted_at = now()").await;
    let deleted = post().set(Post::votes, 1).run(&pool).await;
    assert!(matches!(deleted, Err(RepoError::NotFound)), "{deleted:?}");
}

/// Another reading of `post`, whose votes are no text.
#[expect(dead_code, reason = "it is refused, so no field of it is read")]
#[entity(table = "post")]
struct Worded {
    id: Uuid,
    votes: String,
}

#[tokio::test]
async fn a_write_its_field_would_not_read_back_changes_nothing_and_names_it() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    let given = NewPost {
        preferences: preferring("light", 1),
        ..new("a")
    };
    let row = Repo::unscoped()
        .insert(given)
        .run(&pool)
        .await
        .expect("a row");
    let post = || Repo::<Post>::unscoped().update(row.id);
    for (place, value) in [("retries", 300), ("theme", 1)] {
        let refused = post().set(Post::preferences.path(place), value).run(&pool);
        let refused = refused.await.expect_err("no `Preferences`");
        let said = refused.to_string();
        assert!(said.starts_with("`Post.preferences` reads jsonb"), "{said}");
        assert!(said.contains(place) && !said.contains("300"), "{said}");
    }
    let worded = Repo::<Worded>::unscoped()
        .update(row.id)
        .set(Worded::votes, "1");
    let worded = worded.statement().expect("nobody's rules are read");
    let worded = worded.expect("every live row is reached");
    let refused = lease.one(worded, Worded::info(), Worded::read).await;
    let refused = refused.map(drop).expect_err("a number");
    assert_eq!(
        refused.to_string(),
        "`Worded.votes` reads text, and its column holds another type"
    );
    assert_eq!(refused.code(), Some("42804"));
    let kept = Repo::unscoped().limit(None).find_on(row.id, lease).await;
    assert_eq!(kept.expect("it reads"), Some(row));
}

/// Another reading of `post`, whose organisation is no key of its table's.
#[expect(dead_code, reason = "it is refused, so no field of it is read")]
#[entity(table = "post")]
struct Unkeyed {
    #[column(key)]
    org_id: i64,
    title: String,
}

#[tokio::test]
async fn an_update_by_a_key_two_rows_hold_changes_neither() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    for slug in ["a", "b"] {
        let row = Repo::unscoped().insert(new(slug)).run(&pool).await;
        row.expect("a row");
    }
    let both = Repo::<Unkeyed>::unscoped()
        .update(7)
        .set(Unkeyed::title, "Over");
    let refused = both.run(&pool).await.expect_err("two rows");
    assert_eq!(
        refused.to_string(),
        "several rows of `Unkeyed` hold the key it is found by, so nothing it wrote is kept"
    );
    let kept = Repo::<Post>::unscoped().filter(Post::title.eq("First"));
    assert_eq!(kept.all_on(lease).await.expect("it reads").len(), 2);
}

/// A document whose shape is the test's, in the column of [`Post::preferences`].
#[expect(dead_code, reason = "its document alone is read")]
#[entity(table = "post")]
struct Loose {
    id: Uuid,
    preferences: Option<Json<serde_json::Value>>,
}

#[tokio::test]
async fn a_path_makes_the_objects_leading_to_it_where_a_null_or_nothing_stands() {
    let (_database, pool) = posts().await;
    let row = Repo::unscoped()
        .insert(new("a"))
        .run(&pool)
        .await
        .expect("a row");
    let row = || Repo::<Loose>::unscoped().update(row.id);
    let path = |keys| Loose::preferences.path(keys);
    for (stands, becomes) in [
        (
            None,
            json!({"a": {"b": {"c": 1}, "d": 2}, "counts": {"2026": 3}}),
        ),
        (
            Some(json!({"a": null, "counts": null, "kept": null})),
            json!({"a": {"b": {"c": 1}, "d": 2}, "counts": {"2026": 3}, "kept": null}),
        ),
        (
            Some(json!({"a": {"b": null, "e": 5}, "counts": {"2025": 4}})),
            json!({"a": {"b": {"c": 1}, "d": 2, "e": 5}, "counts": {"2025": 4, "2026": 3}}),
        ),
    ] {
        let said = format!("{stands:?}");
        let set = row().set(Loose::preferences, stands.map(Json));
        set.run(&pool).await.expect("a document");
        let set = row().set(path("a.b.c"), 1).set(path("a.d"), 2);
        let set = set.set(path("counts.2026"), 3).run(&pool).await;
        let set = set.expect(&said);
        assert_eq!(set.preferences.map(|held| held.0), Some(becomes), "{said}");
    }
    let set = row().set(path("counts"), 7).run(&pool).await;
    set.expect("a number stands there");
    let under = row().set(path("counts.2026"), 3).run(&pool).await;
    under.map(drop).expect_err("a number holds nothing");
}
