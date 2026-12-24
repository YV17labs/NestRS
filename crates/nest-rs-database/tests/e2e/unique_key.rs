//! An insert that meets a row on a real server: a deleted one, a null, a partition, and
//! another session's.

use std::time::Duration;

use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    ErrorClass, Insert, Insertion, Lease, Select, Statement, Timestamp, Update, Upsertion,
};
use nest_rs_orm_macros::{entity, expression};
use nest_rs_testing::LogCapture;
use uuid::Uuid;

use crate::harness::{NewPost, Post, define, new, posts};

fn again(slug: &str) -> NewPost {
    NewPost {
        title: "Again".into(),
        ..new(slug)
    }
}

async fn inserted(lease: &mut Lease, slug: &str) -> Post {
    let row = Insert::unscoped(new(slug)).set(Post::votes, 3).run(lease);
    row.await.expect("a row")
}

#[tokio::test]
async fn an_insert_meets_the_live_row_holding_its_key() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    let row = inserted(lease, "a").await;
    let same = || Insert::unscoped(again("a"));

    let met = same().or_existing(Post::email).run(lease).await;
    assert_eq!(met.expect("it runs"), Insertion::Existing(row.clone()));
    let slug = same().or_existing((Post::slug, Post::org_id)).run(lease);
    assert_eq!(
        slug.await.expect("it runs"),
        Insertion::Existing(row.clone())
    );

    // Nothing said: what the insert is given, but the key it met, its own and its dates.
    let logs = LogCapture::install();
    let given = same().set(Post::id, Uuid::now_v7());
    let given = given.set(Post::created_at, Timestamp::now());
    let met = given.or_update(Post::email).run(lease).await;
    let Upsertion::Updated(updated) = met.expect("it runs") else {
        panic!("it was there");
    };
    let texts = logs.find(ORM, "statement");
    let mut texts = texts.iter().filter_map(|line| line.field("text"));
    let update = texts.find(|text| text.starts_with("UPDATE"));
    let update = update.expect("the row it met is written");
    let (set, _) = update.split_once(" WHERE ").expect("the row it met");
    assert!(!set.contains(r#""email""#), "{set}");
    assert!(updated.updated_at > row.updated_at);
    let expected = Post {
        title: "Again".into(),
        updated_at: updated.updated_at,
        ..row.clone()
    };
    assert_eq!(updated, expected);

    // Something said: that alone.
    let met = Insert::unscoped(new("a")).set(Post::votes, 4);
    let met = met.or_update(Post::email);
    let met = met.set(Post::votes, Post::votes + Post::votes.given());
    let Upsertion::Updated(summed) = met.run(lease).await.expect("it runs") else {
        panic!("it was there");
    };
    assert_eq!((summed.votes, &*summed.title), (7, "Again"));

    // What the insert gives is one operand, in a text too.
    let met = Insert::unscoped(new("a")).set(Post::labels, vec!["a", "b"]);
    let last = expression!("cardinality({Post::labels.given()}[2:])" as i32);
    let met = met.or_update(Post::email).set(Post::votes, last);
    let Upsertion::Updated(summed) = met.run(lease).await.expect("it runs") else {
        panic!("it was there");
    };
    assert_eq!(summed.votes, 1);

    // Something said, and nothing of it: the row as it stands.
    let absent = same().or_update(Post::email);
    let absent = absent.set_if_some(Post::title, None::<String>);
    let still = absent.run(lease).await.expect("it runs");
    assert_eq!(still, Upsertion::Updated(summed));

    define(lease, "UPDATE post SET deleted_at = now()").await;
    let met = same().or_existing(Post::email).run(lease).await;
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

/// No row is met by a null, whatever kept the insert's own out.
#[tokio::test]
async fn a_key_holding_a_null_meets_nothing() {
    let (_database, pool) = posts().await;
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    for slug in ["a", "b"] {
        let met = Insert::unscoped(nobody(slug)).or_existing(Post::email);
        let met = met.run(lease).await.expect("it runs");
        assert!(matches!(met, Insertion::New(_)), "{met:?}");
    }
    define(
        lease,
        "CREATE FUNCTION nothing() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NULL; END';
         CREATE TRIGGER nothing BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION nothing()",
    )
    .await;
    let over = || {
        let over = Insert::unscoped(nobody("c")).or_update(Post::email);
        over.set(Post::title, "Over")
    };
    let kept_out = over().run(lease).await.map(drop);
    let kept_out = kept_out.expect_err("a trigger keeps it out");
    assert_eq!(
        kept_out.to_string(),
        "a trigger of its table kept the row of `Post` out, so the write is not kept"
    );
    define(
        lease,
        "DROP TRIGGER nothing ON post; DELETE FROM post WHERE slug = 'b'; DROP INDEX post_email;
         CREATE UNIQUE INDEX post_email ON post (email) NULLS NOT DISTINCT WHERE deleted_at IS NULL",
    )
    .await;
    let held = over().run(lease).await.map(drop);
    let held = held.expect_err("the index says its null is held");
    assert_eq!(held.class(), ErrorClass::UniqueViolation);
    let rows = Select::<Post>::unscoped().all(lease).await;
    let titles: Vec<String> = rows
        .expect("it reads")
        .into_iter()
        .map(|row| row.title)
        .collect();
    assert_eq!(titles, ["First"]);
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
    let met = Insert::unscoped(new("a")).or_update(Post::email);
    let met = met.run(lease).await.expect("it runs");
    assert!(matches!(met, Upsertion::New(_)), "{met:?}");
    let met = Insert::unscoped(new("b")).or_existing(Post::email);
    let met = met.run(lease).await.expect("it runs");
    assert!(matches!(met, Insertion::New(_)), "{met:?}");
    let sent = logs.find(ORM, "statement");
    let sent: Vec<_> = sent
        .iter()
        .filter_map(|line| line.field("summary"))
        .collect();
    let post =
        |read: &str| ["BEGIN", "INSERT post", read, "INSERT post", "COMMIT"].map(String::from);
    assert_eq!(sent, [post("UPDATE post"), post("SELECT post")].concat());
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
    let mut lease = pool.lease().await.expect("a connection");
    let lease = &mut lease;
    let row = inserted(lease, "a").await;
    let owned = NewOwned {
        email: row.email.clone(),
        slug: "b".into(),
        title: "Again".into(),
    };
    let met = Insert::unscoped(owned).set(Owned::org_id, 8);
    let met = met.or_update(Owned::email).run(lease).await;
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

/// What a `DO UPDATE` tells a new row by, no partition answers.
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
    let write = |votes| Insert::unscoped(entry(votes)).or_update((Entry::org_id, Entry::slug));
    let first = write(1).run(lease).await.expect("it runs");
    let Upsertion::New(first) = first else {
        panic!("nothing was there");
    };
    let Upsertion::Updated(second) = write(2).run(lease).await.expect("it runs") else {
        panic!("it was there");
    };
    assert_eq!((second.id, second.votes), (first.id, 2));

    // A partition names itself, and its own index.
    let refused = Insert::unscoped(entry(3)).run(lease).await.map(drop);
    let refused = refused.expect_err("the slug is held");
    assert_eq!(refused.class(), ErrorClass::UniqueViolation);
    assert!(refused.to_string().contains("entry_7"), "{refused}");
}

#[tokio::test]
async fn an_insert_waits_for_the_one_another_session_holds() {
    let (_database, pool) = posts().await;
    let mut one = pool.lease().await.expect("a connection");
    for (end, met) in [(Statement::rollback(), false), (Statement::commit(), true)] {
        one.run(&Statement::begin()).await.expect("it opens");
        inserted(&mut one, "a").await;
        let other = pool.clone();
        let waiting = tokio::spawn(async move {
            let mut two = other.lease().await.expect("another");
            two.run(&Statement::begin()).await.expect("it opens");
            let answer = Insert::unscoped(again("a")).or_existing(Post::email);
            let answer = answer.run(&mut two).await.expect("it runs");
            two.run(&Statement::rollback()).await.expect("it ends");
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
    let row = inserted(lease, "a").await;
    let other = inserted(lease, "b").await;
    let key = Insert::unscoped(new("c")).set(Post::id, row.id);
    let email = Update::<Post>::unscoped(other.id).set(Post::email, "a@b.c");
    let slug = Insert::unscoped(new("c")).set(Post::slug, "a");
    let refused = [
        (key.run(lease).await.map(drop), "`Post.id`"),
        (email.run(lease).await.map(drop), "`Post.email`"),
        (
            slug.run(lease).await.map(drop),
            "`Post.org_id` and `Post.slug`",
        ),
    ];
    for (refused, fields) in refused {
        let refused = refused.expect_err("it is held");
        assert_eq!(refused.class(), ErrorClass::UniqueViolation);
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
    let met = Insert::unscoped(new("a"))
        .or_existing(Post::email)
        .run(lease);
    let met = met.await.expect_err("no index of the live rows is there");
    assert_eq!(met.class(), ErrorClass::UniqueViolation);
    let live = Select::<Post>::unscoped().all(lease).await;
    assert_eq!(live.expect("it reads"), []);
}
