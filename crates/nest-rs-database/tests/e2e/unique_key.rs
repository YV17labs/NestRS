//! An insert that meets a row on a real server: a deleted one, a null, a partition, and
//! another session's.

use std::time::Duration;

use nest_rs_database::__private::{DatabasePool, Entity as _, Statement, Timestamp};
use nest_rs_orm::__private::{Insertion, Repo, RepoError, Upsertion};
use nest_rs_orm_macros::{entity, expression};
use nest_rs_testing::LogCapture;
use uuid::Uuid;

use crate::harness::{NewPost, OnLease as _, Post, define, new, posts, said};
use crate::on_pool::OnPool as _;

fn again(slug: &str) -> NewPost {
    NewPost {
        title: "Again".into(),
        ..new(slug)
    }
}

async fn inserted(pool: &DatabasePool, slug: &str) -> Post {
    let row = Repo::unscoped().insert(new(slug)).set(Post::votes, 3);
    row.run(pool).await.expect("a row")
}

#[tokio::test]
async fn an_insert_meets_the_live_row_holding_its_key() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    let row = inserted(&pool, "a").await;
    let same = || Repo::unscoped().insert(again("a"));

    let met = same().or_existing(Post::email).run(&pool).await;
    assert_eq!(met.expect("it runs"), Insertion::Existing(row.clone()));
    let slug = same().or_existing((Post::slug, Post::org_id)).run(&pool);
    assert_eq!(
        slug.await.expect("it runs"),
        Insertion::Existing(row.clone())
    );

    // Nothing said: what the insert is given, but the key it met, its own and its dates.
    let logs = LogCapture::install();
    let given = same().set(Post::id, Uuid::now_v7());
    let given = given.set(Post::created_at, Timestamp::now());
    let met = given.or_update(Post::email).run(&pool).await;
    let Upsertion::Updated(updated) = met.expect("it runs") else {
        panic!("it was there");
    };
    let sent = said(&logs, &mut 0);
    assert_eq!(sent, ["BEGIN", "INSERT post", "COMMIT"]);
    assert!(updated.updated_at > row.updated_at);
    let expected = Post {
        title: "Again".into(),
        updated_at: updated.updated_at,
        ..row.clone()
    };
    assert_eq!(updated, expected);

    // Something said: that alone.
    let met = Repo::unscoped().insert(new("a")).set(Post::votes, 4);
    let met = met.or_update(Post::email);
    let met = met.set(Post::votes, Post::votes + Post::votes.given());
    let Upsertion::Updated(summed) = met.run(&pool).await.expect("it runs") else {
        panic!("it was there");
    };
    assert_eq!((summed.votes, &*summed.title), (7, "Again"));

    // What the insert gives is one operand, in a text too.
    let met = Repo::unscoped()
        .insert(new("a"))
        .set(Post::labels, vec!["a", "b"]);
    let last = expression!("cardinality({Post::labels.given()}[2:])" as i32);
    let met = met.or_update(Post::email).set(Post::votes, last);
    let Upsertion::Updated(summed) = met.run(&pool).await.expect("it runs") else {
        panic!("it was there");
    };
    assert_eq!(summed.votes, 1);

    // Something said, and nothing of it: the row as it stands.
    let absent = same().or_update(Post::email);
    let absent = absent.set_if_some(Post::title, None::<String>);
    let still = absent.run(&pool).await.expect("it runs");
    assert_eq!(still, Upsertion::Updated(summed));

    define(lease, "UPDATE post SET deleted_at = now()").await;
    let met = same().or_existing(Post::email).run(&pool).await;
    let Insertion::New(fresh) = met.expect("it runs") else {
        panic!("a deleted row holds nothing");
    };
    assert_ne!(fresh.id, row.id);
}

fn nobody(slug: &str) -> NewPost {
    NewPost {
        email: None,
        ..new(slug)
    }
}

/// No row is met by a null, whatever its column holds by default and whatever kept the insert's own
/// out.
#[tokio::test]
async fn a_key_holding_a_null_meets_nothing() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    define(
        lease,
        "ALTER TABLE post ALTER email SET DEFAULT 'ada@example.com'",
    )
    .await;
    for slug in ["a", "b"] {
        let met = Repo::unscoped()
            .insert(nobody(slug))
            .or_existing(Post::email);
        let met = met.run(&pool).await.expect("it runs");
        assert!(matches!(met, Insertion::New(_)), "{met:?}");
    }
    define(
        lease,
        "CREATE FUNCTION nothing() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NULL; END';
         CREATE TRIGGER nothing BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION nothing()",
    )
    .await;
    let over = || {
        let over = Repo::unscoped().insert(nobody("c")).or_update(Post::email);
        over.set(Post::title, "Over")
    };
    let kept_out = over().run(&pool).await.map(drop);
    // One whose key is no null meets none either, and says the same.
    let or_read = Repo::unscoped().insert(new("c")).or_existing(Post::email);
    for kept_out in [kept_out, or_read.run(&pool).await.map(drop)] {
        let kept_out = kept_out.expect_err("a trigger keeps it out");
        assert_eq!(
            kept_out.to_string(),
            "a trigger of its table kept the row of `Post` out, so nothing it wrote is kept"
        );
    }
    define(
        lease,
        "DROP TRIGGER nothing ON post; DELETE FROM post WHERE slug = 'b'; DROP INDEX post_email;
         CREATE UNIQUE INDEX post_email ON post (email) NULLS NOT DISTINCT WHERE deleted_at IS NULL",
    )
    .await;
    // Unless the index says that two nulls are one.
    let met = over().run(&pool).await.expect("it runs");
    assert!(matches!(met, Upsertion::Updated(met) if met.slug == "a" && met.title == "Over"));
}

/// A trigger keeps the first insert out, as a row deleted right after it is met does.
#[tokio::test]
async fn a_row_gone_before_it_is_read_is_inserted_in_the_one_transaction() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    define(
        lease,
        "CREATE SEQUENCE tries;
         CREATE FUNCTION later() RETURNS trigger LANGUAGE plpgsql AS
             'BEGIN IF nextval(''tries'') % 2 = 1 THEN RETURN NULL; END IF; RETURN NEW; END';
         CREATE TRIGGER later BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION later()",
    )
    .await;
    let logs = LogCapture::install();
    let met = Repo::unscoped().insert(new("b")).or_existing(Post::email);
    let met = met.run(&pool).await.expect("it runs");
    assert!(matches!(met, Insertion::New(_)), "{met:?}");
    let sent = [
        "BEGIN",
        "INSERT post",
        "SELECT post",
        "SELECT post",
        "INSERT post",
        "COMMIT",
    ];
    assert_eq!(said(&logs, &mut 0), sent);
}

/// Another reading of `post`, whose organisation is what its caller is granted.
#[expect(dead_code, reason = "a few of its fields tell what became of the row")]
#[entity(table = "post")]
struct Owned {
    id: Uuid,
    #[column(granted)]
    org_id: i64,
    #[column(unique)]
    email: Option<String>,
    slug: String,
    title: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    deleted_at: Option<Timestamp>,
}

#[tokio::test]
async fn a_row_met_keeps_what_it_was_granted() {
    let (_database, pool) = posts().await;
    let row = inserted(&pool, "a").await;
    let owned = NewOwned {
        email: row.email.clone(),
        slug: "b".into(),
        title: "Again".into(),
    };
    let met = Repo::unscoped().insert(owned).set(Owned::org_id, 8);
    let met = met.or_update(Owned::email).run(&pool).await;
    let Upsertion::Updated(met) = met.expect("it runs") else {
        panic!("it was there");
    };
    assert_eq!(
        (met.org_id, &*met.slug, &*met.title),
        (row.org_id, "b", "Again")
    );
}

#[entity(unique(org_id, slug))]
struct Entry {
    #[column(key)]
    org_id: i64,
    #[column(key)]
    id: Uuid,
    slug: String,
    votes: i32,
}

#[tokio::test]
async fn a_partitioned_table_is_met_as_any_other() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    define(
        lease,
        "CREATE TABLE entry (org_id bigint, id uuid, slug text NOT NULL, votes integer NOT NULL,
                             PRIMARY KEY (org_id, id), UNIQUE (org_id, slug))
             PARTITION BY LIST (org_id);
         CREATE TABLE entry_7 PARTITION OF entry FOR VALUES IN (7)",
    )
    .await;
    let entry = |votes| NewEntry {
        org_id: 7,
        id: Uuid::now_v7(),
        slug: "a".into(),
        votes,
    };
    let write = |votes| {
        Repo::unscoped()
            .insert(entry(votes))
            .or_update((Entry::org_id, Entry::slug))
    };
    let first = write(1).run(&pool).await.expect("it runs");
    let Upsertion::New(first) = first else {
        panic!("nothing was there");
    };
    let Upsertion::Updated(second) = write(2).run(&pool).await.expect("it runs") else {
        panic!("it was there");
    };
    assert_eq!((second.id, second.votes), (first.id, 2));

    // A partition names itself, and its own index.
    let refused = Repo::unscoped().insert(entry(3)).run(&pool).await.map(drop);
    let refused = refused.expect_err("the slug is held");
    let RepoError::UniqueViolation(named) = refused else {
        panic!("a unique key's: {refused}");
    };
    assert_eq!(named.table(), Some("entry_7"));
}

#[tokio::test]
async fn an_insert_waits_for_the_one_another_session_holds() {
    let (_database, pool) = posts().await;
    let mut one = pool.lease().await.expect("a connection");
    for (slug, end, met) in [
        ("a", Statement::rollback(), false),
        ("b", Statement::commit(), true),
    ] {
        one.run(&Statement::begin()).await.expect("it opens");
        let first = Repo::unscoped().insert(new(slug)).statement();
        let first = first.expect("nobody's rules are read");
        let first = one.inserted(first, Post::info(), Post::read).await;
        first.expect("a row");
        let other = pool.clone();
        let waiting = tokio::spawn(async move {
            let answer = Repo::unscoped()
                .insert(again(slug))
                .or_existing(Post::email);
            let answer = answer.run(&other).await.expect("it runs");
            matches!(answer, Insertion::Existing(_))
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!waiting.is_finished(), "the key is held");
        one.run(&end).await.expect("it ends");
        assert_eq!(waiting.await.expect("it ran"), met);
    }
}

#[tokio::test]
async fn a_unique_violation_names_the_fields_and_never_what_they_hold() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    let row = inserted(&pool, "a").await;
    let other = inserted(&pool, "b").await;
    let key = Repo::unscoped().insert(new("c")).set(Post::id, row.id);
    let email = Repo::<Post>::unscoped()
        .update(other.id)
        .set(Post::email, "a@b.c");
    let slug = Repo::unscoped().insert(new("c")).set(Post::slug, "a");
    let refused = [
        (key.run(&pool).await.map(drop), "`Post.id`"),
        (email.run(&pool).await.map(drop), "`Post.email`"),
        (
            slug.run(&pool).await.map(drop),
            "`Post.org_id` and `Post.slug`",
        ),
    ];
    for (refused, fields) in refused {
        let refused = refused.expect_err("it is held");
        assert!(matches!(refused, RepoError::UniqueViolation(_)));
        let said = format!("database error 23505: another row holds the same {fields}");
        assert_eq!(refused.to_string(), said);
    }

    // An index of every row, which the deleted one still holds: no live row is met.
    define(
        lease,
        "UPDATE post SET deleted_at = now(); DROP INDEX post_email;
         CREATE UNIQUE INDEX post_email ON post (email)",
    )
    .await;
    let again = || Repo::unscoped().insert(new("a"));
    let read = again().or_existing(Post::email).run(&pool).await.map(drop);
    let changed = again().or_update(Post::email).set(Post::title, "Over");
    let changed = changed.run(&pool).await.map(drop);
    for refused in [read, changed] {
        let refused = refused.expect_err("no index of the live rows is there");
        assert!(
            matches!(refused, RepoError::UniqueViolation(_)),
            "{refused}"
        );
    }
    let live = Repo::<Post>::unscoped().limit(None).all_on(lease).await;
    assert_eq!(live.expect("it reads"), []);
}
