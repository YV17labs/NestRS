//! A write that waited for its row: what a rule, or its caller, asks through a relation or of a
//! select is asked of the row as the transaction it waited for left it, never as it stood before.

use std::pin::Pin;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Delete, Manage, Read, Update};
use nest_rs_database::__private::Condition;
use nest_rs_orm::__private::{Repo, RepoError};

use crate::BLOG;
use crate::blog::{Author, Failed, For, NewPost, Post, PostStatus, ability, unit};
use crate::lab::{Lab, run};
use crate::repo_chunks::WAITS_FOR_A_LOCK;

type Written = Pin<Box<dyn Future<Output = Result<u64, RepoError>> + Send>>;

/// A write of the post whose slug and title are its id, where `asked` too, and how many it wrote.
type Write = fn(i64, Condition<Post>) -> Written;

fn new(id: i64) -> NewPost {
    let slug = format!("w{id}");
    NewPost {
        slug: slug.clone(),
        title: slug,
    }
}

/// Every write that finds a stored row, by what it is said, and whether it takes a condition.
const WRITES: [(&str, bool, Write); 13] = [
    ("update", false, |id, _| {
        Box::pin(async move {
            Repo::<Post>::update(id)
                .set(Post::title, "New")
                .await
                .map(|_| 1)
        })
    }),
    ("delete", false, |id, _| {
        Box::pin(async move { Repo::<Post>::delete(id).await.map(|()| 1) })
    }),
    ("soft delete", false, |id, _| {
        Box::pin(async move { Repo::<Post>::soft_delete(id).await.map(|()| 1) })
    }),
    ("update many", true, |id, asked| {
        Box::pin(async move {
            let these = Post::id.eq(id) & asked;
            Repo::<Post>::update_many(these)
                .set(Post::title, "New")
                .await
        })
    }),
    ("update the first", true, |id, asked| {
        Box::pin(async move {
            let first = Repo::<Post>::update_many(Post::id.eq(id) & asked);
            let first = first.order_by(Post::id.asc()).limit(1);
            first.set(Post::title, "New").await
        })
    }),
    ("delete many", true, |id, asked| {
        Box::pin(async move { Repo::<Post>::delete_many(Post::id.eq(id) & asked).await })
    }),
    ("delete the first", true, |id, asked| {
        Box::pin(async move {
            let first = Repo::<Post>::delete_many(Post::id.eq(id) & asked);
            first.order_by(Post::id.asc()).limit(1).await
        })
    }),
    ("soft delete many", true, |id, asked| {
        Box::pin(async move { Repo::<Post>::soft_delete_many(Post::id.eq(id) & asked).await })
    }),
    ("soft delete the first", true, |id, asked| {
        Box::pin(async move {
            let first = Repo::<Post>::soft_delete_many(Post::id.eq(id) & asked);
            first.order_by(Post::id.asc()).limit(1).await
        })
    }),
    ("restore", false, |id, _| {
        Box::pin(async move { Repo::<Post>::restore(id).await.map(|_| 1) })
    }),
    ("restore many", true, |id, asked| {
        Box::pin(async move { Repo::<Post>::restore_many(Post::id.eq(id) & asked).await })
    }),
    ("upsert", false, |id, _| {
        Box::pin(async move {
            let met = Repo::insert(new(id)).set(Post::status, PostStatus::Draft);
            let met = met.set(Post::org_id, 1).set(Post::author_id, 1);
            met.or_update(Post::slug)
                .set(Post::title, "New")
                .await
                .map(|_| 1)
        })
    }),
    ("upsert many", false, |id, _| {
        Box::pin(async move {
            let met = new(id).set(Post::status, PostStatus::Draft);
            let met = met.set(Post::org_id, 1).set(Post::author_id, 1);
            let met = Repo::insert_many([met]).or_update(Post::slug);
            met.set(Post::title, "New")
                .await
                .map(|rows| rows.len() as u64)
        })
    }),
];

/// The authors of org 1 a post is moved between: `ada` holds it, `zoe` is as free as she is, and
/// `kim` is banned.
const AUTHORS: &str = "INSERT INTO author (id, org_id, name, banned) \
     VALUES (6, 1, 'zoe', false), (7, 1, 'kim', true); ANALYZE author";

const TO_ZOE: &str = "UPDATE post SET author_id = 6";
const TO_KIM: &str = "UPDATE post SET author_id = 7";

/// One who may do what `more` says.
fn caller(more: impl FnOnce(&mut RowRules<'_>)) -> For {
    For::Caller(ability(more))
}

/// What each of `writes` answers of a post of `ada`'s that another transaction `gives` while it is
/// waited for, and whether the post was written.
async fn given_meanwhile(
    gives: &str,
    writes: impl Iterator<Item = (&'static str, Write)>,
    caller: impl Fn() -> For,
    asked: impl Fn() -> Condition<Post>,
) -> Vec<(&'static str, Result<u64, RepoError>, bool)> {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(AUTHORS).await;
    let mut answers = Vec::new();
    for (place, (said, write)) in writes.enumerate() {
        let id = 1000 + i64::try_from(place).expect("a few");
        let deleted = said.starts_with("restore");
        let since = if deleted { "now()" } else { "NULL" };
        lab.execute(&format!(
            "INSERT INTO post (id, org_id, author_id, slug, title, status, created_at, updated_at, deleted_at) \
             VALUES ({id}, 1, 1, 'w{id}', 'w{id}', 'draft', now(), now(), {since}); ANALYZE post"
        ))
        .await;
        let (pool, mut other) = (lab.pool(), lab.session().await);
        run(&mut other, &format!("BEGIN; {gives} WHERE id = {id}")).await;
        let commits = async {
            lab.until_true(WAITS_FOR_A_LOCK).await;
            run(&mut other, "COMMIT").await;
        };
        let (written, ()) = tokio::join!(unit(pool, caller(), write(id, asked())), commits);
        let written = match written {
            Ok(count) => Ok(count),
            Err(Failed::Repo(met)) => Err(met),
            Err(Failed::Unit(met)) => panic!("{said}: {met}"),
        };
        let stands: Vec<(String, bool)> = lab
            .rows(&format!(
                "SELECT title, deleted_at IS NOT NULL FROM post WHERE id = {id}"
            ))
            .await;
        let left = [(format!("w{id}"), deleted)];
        answers.push((said, written, stands != left));
    }
    answers
}

fn every() -> impl Iterator<Item = (&'static str, Write)> {
    WRITES.iter().map(|(said, _, write)| (*said, *write))
}

/// Those that take a condition of their caller's.
fn by_condition() -> impl Iterator<Item = (&'static str, Write)> {
    let of = WRITES.iter().filter(|(_, takes, _)| *takes);
    of.map(|(said, _, write)| (*said, *write))
}

fn anything() -> Condition<Post> {
    Post::id.gt(0)
}

/// That the author of a post is banned, or is not.
type Banned = fn(bool) -> Condition<Post>;

/// It, asked through the relation, and of a select.
const BANNED: [Banned; 2] = [
    |is| Post::author.has(Author::banned.eq(is)),
    |is| {
        let these = Repo::<Author>::unscoped().filter(Author::banned.eq(is));
        Post::author_id.is_in(these.select(Author::id))
    },
];

/// The same, by its author's own value, which no rule asks.
const ASKED: [Banned; 5] = [
    BANNED[0],
    BANNED[1],
    |is| Post::author.select(Author::banned).eq(is),
    |is| Post::author.select(Author::banned.eq(is)).eq(true),
    |is| {
        let alike = Author::id.eq(Author::id) & Author::banned.eq(true);
        let banned = Post::author.filter(alike).select(Author::id);
        if is {
            banned.is_not_null()
        } else {
            banned.is_null()
        }
    },
];

/// One who may do all to the posts of org 1.
fn of_org_one() -> For {
    caller(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Author);
        org.can(Manage, Post);
    })
}

/// One who may do all to the posts of org 1 that meet `when`.
fn of_those(when: Condition<Post>) -> For {
    caller(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Author);
        org.can(Manage, Post).when(when);
    })
}

/// Nothing is written of a post given meanwhile to a banned author, and no answer says it was.
#[track_caller]
fn held(answers: Vec<(&'static str, Result<u64, RepoError>, bool)>) {
    for (said, answered, written) in answers {
        assert!(!written, "{said} wrote it, and answered {answered:?}");
        assert!(matches!(answered, Ok(0) | Err(_)), "{said}: {answered:?}");
    }
}

/// A post given meanwhile to one as free as `ada` is written.
#[track_caller]
fn reached(answers: Vec<(&'static str, Result<u64, RepoError>, bool)>) {
    for (said, answered, written) in answers {
        assert!(matches!(answered, Ok(1)), "{said}: {answered:?}");
        assert!(written, "{said} left it as it was");
    }
}

#[tokio::test]
async fn a_denial_holds_the_row_that_came_under_it() {
    for banned in BANNED {
        let of_every_org = || {
            caller(|rules| {
                rules.can(Read, Author);
                rules.can(Manage, Post);
                rules.cannot(Manage, Post).when(banned(true));
            })
        };
        held(given_meanwhile(TO_KIM, every(), of_every_org, anything).await);
    }
}

#[tokio::test]
async fn a_grant_leaves_the_row_that_moved_out_of_it() {
    for banned in BANNED {
        let but_banned = || of_those(!banned(true));
        held(given_meanwhile(TO_KIM, every(), but_banned, anything).await);
    }
}

/// What an update may leave is asked of the row it starts from.
#[tokio::test]
async fn a_denial_of_what_an_update_leaves_holds_the_row_that_came_under_it() {
    for banned in BANNED {
        let started = || {
            caller(|rules| {
                rules.can(Read, Author);
                rules.can(Manage, Post);
                rules.cannot(Update, Post).from(banned(true));
            })
        };
        let updates = every().filter(|(said, _)| said.starts_with("update"));
        held(given_meanwhile(TO_KIM, updates, started, anything).await);
    }
}

#[tokio::test]
async fn a_grant_reaches_the_row_that_moved_within_it() {
    for banned in BANNED {
        let unbanned = || of_those(banned(false));
        reached(given_meanwhile(TO_ZOE, every(), unbanned, anything).await);
    }
}

#[tokio::test]
async fn what_its_caller_asks_is_asked_of_the_row_as_it_is() {
    for banned in ASKED {
        held(given_meanwhile(TO_KIM, by_condition(), of_org_one, || !banned(true)).await);
        reached(given_meanwhile(TO_ZOE, by_condition(), of_org_one, || banned(false)).await);
    }
}

/// One who may write every post, and reads those whose author is not banned.
fn reader_of_unbanned(banned: Banned) -> For {
    caller(|rules| {
        rules.can(Read, Author);
        rules.can((Read, Update, Delete), Post);
        rules.cannot(Read, Post).when(banned(true));
    })
}

/// A title is told of a post its caller reads alone, which one given to `kim` is no more.
#[tokio::test]
async fn what_a_write_asks_is_asked_of_a_row_its_caller_reads_still() {
    let titled = || Post::title.starts_with("w");
    for banned in BANNED {
        let reader = || reader_of_unbanned(banned);
        held(given_meanwhile(TO_KIM, by_condition(), reader, titled).await);
        reached(given_meanwhile(TO_ZOE, by_condition(), reader, titled).await);
    }
}

/// The authors are read as they were when the write began, and its answer is of a post it left live.
#[tokio::test]
async fn a_soft_delete_that_left_the_row_live_does_not_say_it_is_deleted() {
    let frees = format!("UPDATE author SET banned = false WHERE id = 7; {TO_KIM}");
    for banned in BANNED {
        let soft = every().filter(|(said, _)| *said == "soft delete");
        held(given_meanwhile(&frees, soft, || of_those(banned(false)), anything).await);
    }
}
