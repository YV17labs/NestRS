//! Covers `src/repo_sync.rs`: the links of a row, made those it is given.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs_authz::{Create, Delete, Read, Update};
use nest_rs_core::Secret;
use nest_rs_database::__private::{
    BelongsTo, BelongsToMany, Date, Decimal, Json, Link, LocalDateTime, Time, Timestamp,
};
use nest_rs_orm::__private::{Repo, RepoError, Synced, retry_on_conflict};
use nest_rs_orm_macros::{column_enum, column_group, condition, entity};
use uuid::Uuid;

use crate::BLOG;
use crate::blog::{Failed, For, Post, PostTag, TAGS, Tag, ability, forbidden, unit, unknown};
use crate::lab::Lab;
use crate::link::{ALONE, editor, held, refused, tags, unpinner};
use crate::projects::{Membership, PROJECTS, Person, Project, Seat};
use crate::repo_chunks::WAITS_FOR_A_LOCK;
use crate::retry::lab_with;

/// The links given, and those their caller does not see, against a model of each post.
#[tokio::test]
async fn the_links_of_a_row_become_those_given() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    let posts: Vec<(i64,)> = lab
        .rows("SELECT id FROM post WHERE org_id = 1 AND deleted_at IS NULL ORDER BY id")
        .await;
    let live: Vec<(i64,)> = lab
        .rows("SELECT id FROM tag WHERE org_id = 1 AND deleted_at IS NULL ORDER BY id")
        .await;
    let live: Vec<i64> = live.into_iter().map(|(id,)| id).collect();
    let mut changed = (0, 0, 0);
    for (round, (post,)) in posts.into_iter().chain([(100,), (110,)]).enumerate() {
        let before = held(&mut lab, post).await;
        let shown = |link: &&(i64, i64, bool, i64, bool)| !link.4 && live.contains(&link.0);
        let stood: BTreeMap<i64, i64> = before
            .iter()
            .filter(shown)
            .map(|link| (link.0, link.1))
            .collect();
        // Some of those that stand, some elsewhere, and some new.
        let given: Vec<(i64, i64)> = live
            .iter()
            .filter(|tag| !before.iter().any(|link| link.4 && link.0 == **tag))
            .filter(|tag| !(**tag as usize + round).is_multiple_of(3))
            .map(|&tag| match stood.get(&tag) {
                Some(&at) if tag % 2 == 0 => (tag, at),
                _ => (tag, tag * 100 + round as i64),
            })
            .collect();
        let links = given
            .clone()
            .into_iter()
            .map(|(tag, at)| Link::to(tag).set(PostTag::position, at));
        let synced = unit(lab.pool(), editor(), async {
            Repo::sync(Post::tags, post, links.collect::<Vec<_>>()).await
        });
        let Synced {
            attached,
            updated,
            detached,
            ..
        } = synced.await.expect("synced");
        let new: Vec<_> = given
            .iter()
            .filter(|(tag, _)| !stood.contains_key(tag))
            .copied()
            .collect();
        let other: Vec<_> = given
            .iter()
            .filter(|(tag, at)| stood.get(tag).is_some_and(|stood| stood != at))
            .copied()
            .collect();
        let gone: Vec<_> = stood
            .iter()
            .filter(|(tag, _)| !given.iter().any(|(given, _)| given == *tag))
            .map(|(tag, at)| (*tag, *at))
            .collect();
        assert_eq!(
            (tags(&attached), tags(&updated), tags(&detached)),
            (new.clone(), other.clone(), gone.clone()),
            "{post}"
        );
        changed = (
            changed.0 + new.len(),
            changed.1 + other.len(),
            changed.2 + gone.len(),
        );
        let mut model: BTreeMap<i64, (i64, bool)> = before
            .iter()
            .filter(|link| !shown(link))
            .map(|link| (link.0, (link.1, link.4)))
            .collect();
        model.extend(given.iter().map(|&(tag, at)| (tag, (at, false))));
        let after: BTreeMap<i64, (i64, bool)> = held(&mut lab, post)
            .await
            .into_iter()
            .map(|link| (link.0, (link.1, link.4)))
            .collect();
        assert_eq!(after, model, "{post}");
        // Given again, it changes nothing.
        let links: Vec<_> = given
            .iter()
            .map(|&(tag, at)| Link::to(tag).set(PostTag::position, at))
            .collect();
        let again = unit(lab.pool(), editor(), async {
            Repo::sync(Post::tags, post, links).await
        });
        let again = again.await.expect("synced");
        assert!(again.attached.is_empty() && again.updated.is_empty() && again.detached.is_empty());
    }
    assert!(
        changed.0 > 10 && changed.1 > 10 && changed.2 > 10,
        "{changed:?}"
    );
    // None, and one named twice, the first being the one.
    let none = unit(lab.pool(), editor(), async {
        let none = Repo::sync(Post::tags, 100, Vec::<i64>::new()).await?;
        assert!(!none.detached.is_empty() && none.attached.is_empty());
        let twice = [3, 3]
            .into_iter()
            .zip([1, 2])
            .map(|(tag, at)| Link::to(tag).set(PostTag::position, at));
        let twice = twice.collect::<Vec<_>>();
        let made = Repo::sync(Post::tags, 100, twice).await?;
        assert_eq!(tags(&made.attached), [(3, 1)]);
        let twice = [
            Link::to(3).set(PostTag::position, 5),
            Link::to(3).set(PostTag::position, 6),
        ];
        let made = Repo::sync(Post::tags, 100, twice).await?;
        assert_eq!(
            (made.attached.len(), tags(&made.updated)),
            (0, vec![(3, 5)])
        );
        Ok(())
    });
    none.await.expect("synced");
}

/// What the second of two syncs of the post 100 is answered, `[1, 2]` then `[3]`, where it began before
/// the first was kept, and the links they leave.
async fn crossed(lab: &mut Lab) -> (Result<Synced<PostTag>, Failed>, Vec<i64>) {
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag WHERE post_id = 100")
        .await;
    let link = |tag| Link::to(tag).set(PostTag::position, 0);
    let (made, first) = tokio::sync::oneshot::channel();
    let (go, held_until) = tokio::sync::oneshot::channel::<()>();
    let one = tokio::spawn(unit(lab.pool(), editor(), async move {
        Repo::sync(Post::tags, 100, [1, 2].map(link)).await?;
        made.send(()).expect("told");
        held_until.await.expect("let go");
        Ok(())
    }));
    first.await.expect("the first is written");
    let other = async move { Repo::sync(Post::tags, 100, [link(3)]).await };
    let other = tokio::spawn(unit(lab.pool(), editor(), other));
    lab.until_true(WAITS_FOR_A_LOCK).await;
    go.send(()).expect("told");
    one.await.expect("run").expect("synced");
    let other = other.await.expect("run");
    let left = held(lab, 100).await;
    (other, left.into_iter().map(|link| link.0).collect())
}

/// The second waits for the first, then reads what it left: the links are those of one, never of both.
#[tokio::test]
async fn two_syncs_of_one_row_leave_the_links_of_one() {
    let mut lab = Lab::holding(BLOG).await;
    let (other, left) = crossed(&mut lab).await;
    let other = other.expect("synced");
    assert_eq!(
        (tags(&other.attached), tags(&other.detached)),
        (vec![(3, 0)], vec![(1, 0), (2, 0)])
    );
    assert_eq!(left, [3]);
}

#[tokio::test]
async fn a_sync_that_would_read_the_links_of_before_is_run_again_or_refused() {
    let mut lab = lab_with("default_transaction_isolation = 'serializable'").await;
    let (other, left) = crossed(&mut lab).await;
    let lost = matches!(other, Err(Failed::Repo(RepoError::SerializationFailure(_))));
    assert_eq!((lost, left), (true, vec![1, 2]));
    let mut lab = lab_with("default_transaction_isolation = 'repeatable read'").await;
    lab.execute(TAGS).await;
    let before = held(&mut lab, 100).await;
    let met = unit(lab.pool(), editor(), async {
        Repo::sync(Post::tags, 100, Vec::<i64>::new()).await
    });
    assert_eq!(
        refused(met.await),
        "a sync reads the links of a row once it holds it, and `repeatable read` shows those of before: \
         run it under `read committed` or `serializable`"
    );
    assert_eq!(held(&mut lab, 100).await, before);
}

/// A sync waits for who erases one of the links, and finds it gone: it is neither refused nor told.
#[tokio::test]
async fn a_link_another_session_erases_is_none_of_those_found() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag WHERE post_id = 100; INSERT INTO post_tag VALUES (100, 1, 1, 0, false, NULL)").await;
    let mut other = lab.session().await;
    crate::lab::run(
        &mut other,
        "BEGIN; DELETE FROM post_tag WHERE post_id = 100",
    )
    .await;
    let sync = async { Repo::sync(Post::tags, 100, [Link::to(2).set(PostTag::position, 0)]).await };
    let waits = tokio::spawn(unit(lab.pool(), editor(), sync));
    lab.until_true(WAITS_FOR_A_LOCK).await;
    crate::lab::run(&mut other, "COMMIT").await;
    let synced = waits.await.expect("run").expect("synced");
    assert_eq!(
        (tags(&synced.attached), tags(&synced.detached)),
        (vec![(2, 0)], vec![])
    );
}

/// No two tags of a post stand in one place: each write leaves its place before another takes it.
#[tokio::test]
async fn a_place_given_up_is_free_for_another_link() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute(
        "DELETE FROM post_tag; CREATE UNIQUE INDEX ON post_tag (post_id, position); \
         INSERT INTO post_tag VALUES (100, 1, 1, 0, false, NULL), (100, 2, 1, 1, false, NULL)",
    )
    .await;
    let place = |tag, at| Link::to(tag).set(PostTag::position, at);
    let synced = unit(lab.pool(), editor(), async {
        Repo::sync(Post::tags, 100, [place(3, 1), place(2, 0)]).await
    });
    let synced = synced.await.expect("synced");
    assert_eq!(
        (
            tags(&synced.attached),
            tags(&synced.updated),
            tags(&synced.detached)
        ),
        (vec![(3, 1)], vec![(2, 0)], vec![(1, 0)])
    );
}

/// Counted among all that are given: those that stand already are too.
#[tokio::test]
async fn a_refusal_names_the_link_it_is_of() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag; INSERT INTO post_tag VALUES (100, 1, 1, 0, false, NULL), (100, 2, 1, 1, true, NULL)").await;
    let place = |tag, at| Link::to(tag).set(PostTag::position, at);
    for (links, said) in [
        (
            vec![place(1, 0), place(2, 1), place(3, 0), place(5, 0)],
            "rows[3]: tag_id points to no row the caller may read",
        ),
        (
            vec![place(1, 5), place(2, 5)],
            "rows[1]: the caller's grants do not cover the row",
        ),
        (
            vec![
                place(1, 0),
                place(2, 1),
                place(3, 0).set(PostTag::pinned, true),
            ],
            "rows[2]: the caller's grants do not cover pinned",
        ),
        (
            vec![place(1, 0), place(2, 1), Link::to(3)],
            "rows[2]: `PostTag.position` is not written: each link holds it: say it, `Link::to(id).set(PostTag::position, 1)`",
        ),
        (
            vec![place(1, 0), Link::to(2)],
            "rows[1]: `PostTag.position` is not written: each link holds it: say it, `Link::to(id).set(PostTag::position, 1)`",
        ),
    ] {
        let met = unit(lab.pool(), unpinner(), async {
            Repo::sync(Post::tags, 100, links).await
        });
        assert_eq!(refused(met.await), said);
    }
    assert_eq!(
        held(&mut lab, 100).await,
        [(1, 0, false, 1, false), (2, 1, true, 1, false)]
    );
}

/// The tag 5 is deleted, 7 is of another org, and 99 is not there; the post 111 is deleted, and 210 of
/// another org. A sync refused is undone alone.
#[tokio::test]
async fn no_link_is_made_of_a_row_its_writer_does_not_read() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag; INSERT INTO post_tag VALUES (100, 2, 1, 0, false, NULL)")
        .await;
    let link = |tag| Link::to(tag).set(PostTag::position, 0);
    let met = unit(lab.pool(), editor(), async {
        for tag in [5, 7, 99] {
            let met = Repo::sync(Post::tags, 100, [link(1), link(tag)]).await;
            let Err(RepoError::UnknownReference { row, .. }) = &met else {
                panic!("a key out of reach");
            };
            assert_eq!(*row, Some(1));
            assert_eq!(unknown(met), ["tag_id"]);
        }
        for post in [111, 210, 999] {
            let met = Repo::sync(Post::tags, post, [link(1)]).await;
            assert_eq!(unknown(met), ["post_id"]);
            let met = Repo::sync(Post::tags, post, Vec::<i64>::new()).await;
            assert_eq!(unknown(met), ["post_id"]);
        }
        Ok(())
    });
    met.await.expect("each undone alone");
    assert_eq!(held(&mut lab, 100).await, [(2, 0, false, 1, false)]);
    let system = unit(lab.pool(), For::Job, async {
        for post in [111, 999] {
            let one = [Link::to(1).set(PostTag::position, 0)];
            let met = Repo::<Post>::unscoped().sync(Post::tags, post, one);
            let met = met.await;
            assert!(
                matches!(met, Err(RepoError::ForeignKeyViolation(_))),
                "{met:?}"
            );
        }
        Ok(())
    });
    system.await.expect("each undone alone");
}

/// One to a row its writer does not read is neither told nor erased, and stands where it is given.
#[tokio::test]
async fn a_link_to_a_row_out_of_reach_stands_as_it_was() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    let links = "DELETE FROM post_tag; INSERT INTO post_tag VALUES (100, 1, 1, 1, false, NULL), \
        (100, 5, 1, 5, false, NULL), (100, 7, 1, 7, false, NULL), (100, 2, 2, 2, false, NULL)";
    lab.execute(links).await;
    let synced = unit(lab.pool(), editor(), async {
        let given = [3, 5].map(|tag| Link::to(tag).set(PostTag::position, tag));
        Repo::sync(Post::tags, 100, given).await
    });
    let synced = synced.await.expect("synced");
    assert_eq!(
        (
            tags(&synced.attached),
            tags(&synced.updated),
            tags(&synced.detached)
        ),
        (vec![(3, 3)], vec![], vec![(1, 1)])
    );
    // The pair is taken, and nothing more is told of who holds it.
    let place = |tag| Link::to(tag).set(PostTag::position, tag);
    let attached = unit(lab.pool(), editor(), async {
        let made = Repo::attach(Post::tags, 100, [place(2)]);
        made.await.map(drop)
    });
    let synced = unit(lab.pool(), editor(), async {
        let synced = Repo::sync(Post::tags, 100, [place(3), place(2)]);
        synced.await.map(drop)
    });
    for met in [attached.await, synced.await] {
        let taken = matches!(met, Err(Failed::Repo(RepoError::UniqueViolation(_))));
        assert!(taken, "{met:?}");
    }
    let left: Vec<i64> = held(&mut lab, 100)
        .await
        .iter()
        .map(|link| link.0)
        .collect();
    assert_eq!(left, [2, 3, 5, 7]);
}

#[tokio::test]
async fn a_sync_is_held_to_its_writers_grants() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag WHERE post_id = 100; INSERT INTO post_tag VALUES (100, 1, 1, 0, true, NULL), (100, 2, 1, 1, false, NULL)").await;
    let place = |tag, at| Link::to(tag).set(PostTag::position, at);
    // It is told of what it may not erase, nor change, and nothing is done.
    let left = unit(lab.pool(), unpinner(), async {
        assert!(forbidden(Repo::sync(Post::tags, 100, [place(3, 5)]).await).is_empty());
        let both = [place(1, 6), place(2, 1)];
        assert!(forbidden(Repo::sync(Post::tags, 100, both).await).is_empty());
        Ok(())
    });
    left.await.expect("each undone alone");
    // No grant to make one at all.
    let reader = For::Caller(ability(|rules| {
        rules.tenant(1).can(Read, (Post, Tag, PostTag));
    }));
    let left = unit(lab.pool(), reader, async {
        let same = Repo::sync(Post::tags, 100, [place(1, 0), place(2, 1)]).await?;
        assert!(same.attached.is_empty() && same.updated.is_empty() && same.detached.is_empty());
        for links in [
            vec![place(1, 0)],
            vec![place(1, 0), place(2, 7)],
            vec![place(1, 0), place(2, 1), place(3, 0)],
        ] {
            assert!(forbidden(Repo::sync(Post::tags, 100, links).await).is_empty());
        }
        Ok(())
    });
    left.await.expect("each undone alone");
    assert_eq!(
        held(&mut lab, 100).await,
        [(1, 0, true, 1, false), (2, 1, false, 1, false)]
    );
}

/// Whether what they give is what a link holds would tell it.
#[tokio::test]
async fn a_column_its_writer_does_not_read_is_changed_whatever_it_holds() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag; INSERT INTO post_tag VALUES (100, 1, 1, 7, false, NULL), (100, 2, 1, 7, false, NULL)")
        .await;
    for column in [None, Some(PostTag::pinned)] {
        let writer = For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, (Post, Tag));
            org.can(Read, PostTag)
                .fields((PostTag::post_id, PostTag::tag_id, PostTag::position));
            match column {
                None => org.can(Update, PostTag).fields(PostTag::position),
                Some(pinned) => org.can(Update, PostTag).fields(pinned),
            };
        }));
        let synced = unit(lab.pool(), writer, async {
            let mut told = Vec::new();
            for pinned in [false, true] {
                let link = |tag| Link::to(tag).set(PostTag::position, 7);
                let links = [link(1).set(PostTag::pinned, pinned), link(2)];
                told.push(match Repo::sync(Post::tags, 100, links).await {
                    Ok(synced) => (synced.updated.len(), Vec::new()),
                    met => (0, forbidden(met)),
                });
            }
            Ok(told)
        });
        let told = match column {
            None => (0, vec!["pinned".to_owned()]),
            Some(_) => (1, Vec::new()),
        };
        assert_eq!(synced.await.expect("told"), [told.clone(), told]);
    }
}

/// Who links a post meanwhile is not waited for: the link stands once the sync reaches it, and says what it gives.
#[tokio::test]
async fn a_link_made_meanwhile_says_what_the_sync_does() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag").await;
    let mut other = lab.session().await;
    let link = "BEGIN; INSERT INTO post_tag VALUES (100, 1, 1, 0, false, NULL)";
    crate::lab::run(&mut other, link).await;
    let sync = async {
        let given = [2, 1].map(|tag| Link::to(tag).set(PostTag::position, tag * 10));
        Repo::sync(Post::tags, 100, given).await
    };
    let waits = tokio::spawn(unit(lab.pool(), editor(), sync));
    lab.until_true(WAITS_FOR_A_LOCK).await;
    crate::lab::run(&mut other, "COMMIT").await;
    let synced = waits.await.expect("run").expect("synced");
    assert_eq!(
        (tags(&synced.attached), tags(&synced.updated)),
        (vec![(2, 20)], vec![(1, 10)])
    );
    assert_eq!(
        held(&mut lab, 100).await,
        [(1, 10, false, 1, false), (2, 20, false, 1, false)]
    );
}

/// It is met, then erased by another session before the sync holds it: nothing says its writer may not.
#[tokio::test]
async fn a_link_met_then_erased_is_a_race_and_no_refusal() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    // Reads one link once the other session lets go of the name.
    lab.execute(
        "DELETE FROM post_tag; CREATE FUNCTION let_go() RETURNS boolean LANGUAGE plpgsql AS \
         $$ BEGIN PERFORM pg_advisory_xact_lock(7); RETURN true; END $$",
    )
    .await;
    let mut other = lab.session().await;
    let link = "SELECT pg_advisory_lock(7); BEGIN; INSERT INTO post_tag VALUES (100, 1, 1, 0, false, NULL)";
    crate::lab::run(&mut other, link).await;
    let writer = For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Post, Tag));
        org.can((Create, Update, Delete), PostTag);
        org.can(Read, PostTag).when(condition!("let_go()"));
    }));
    let runs = Arc::new(AtomicUsize::new(0));
    let ran = Arc::clone(&runs);
    let waits = tokio::spawn(unit(lab.pool(), writer, async move {
        retry_on_conflict(|| {
            ran.fetch_add(1, Ordering::Relaxed);
            Repo::sync(Post::tags, 100, [Link::to(1).set(PostTag::position, 5)]).into_future()
        })
        .await
    }));
    lab.until_true(WAITS_FOR_A_LOCK).await;
    crate::lab::run(&mut other, "COMMIT").await;
    let met = "SELECT count(*) = 1 FROM pg_stat_activity \
               WHERE datname = current_database() AND wait_event = 'advisory'";
    lab.until_true(met).await;
    let gone = "DELETE FROM post_tag; SELECT pg_advisory_unlock(7)";
    crate::lab::run(&mut other, gone).await;
    let synced = waits.await.expect("run").expect("synced, run again");
    assert_eq!(
        (tags(&synced.attached), synced.updated.len()),
        (vec![(1, 5)], 0)
    );
    assert_eq!(runs.load(Ordering::Relaxed), 2);
}

/// Its writer is asked for no grant to change it.
#[tokio::test]
async fn a_link_made_meanwhile_as_it_is_given_stands() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag").await;
    let mut other = lab.session().await;
    let link = "BEGIN; INSERT INTO post_tag VALUES (100, 1, 1, 0, false, NULL)";
    crate::lab::run(&mut other, link).await;
    let writer = For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Post, Tag, PostTag));
        org.can(Create, PostTag);
    }));
    let sync = async { Repo::sync(Post::tags, 100, [Link::to(1).set(PostTag::position, 0)]).await };
    let waits = tokio::spawn(unit(lab.pool(), writer, sync));
    lab.until_true(WAITS_FOR_A_LOCK).await;
    crate::lab::run(&mut other, "COMMIT").await;
    let synced = waits.await.expect("run").expect("synced");
    assert!(synced.attached.is_empty() && synced.updated.is_empty());
    // Whether a column they do not read holds what they give is not told either.
    let mut told = Vec::new();
    for pinned in [false, true] {
        lab.execute("DELETE FROM post_tag").await;
        crate::lab::run(&mut other, link).await;
        let writer = For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, (Post, Tag));
            org.can(Read, PostTag)
                .fields((PostTag::post_id, PostTag::tag_id, PostTag::position));
            org.can(Create, PostTag);
        }));
        let sync = async move {
            let link = Link::to(1).set(PostTag::position, 0);
            Repo::sync(Post::tags, 100, [link.set(PostTag::pinned, pinned)]).await
        };
        let waits = tokio::spawn(unit(lab.pool(), writer, sync));
        lab.until_true(WAITS_FOR_A_LOCK).await;
        crate::lab::run(&mut other, "COMMIT").await;
        told.push(refused(waits.await.expect("run")));
    }
    assert_eq!(told[0], told[1]);
}

/// Each takes them in the order of their key, whatever the one they are stored in.
#[tokio::test]
async fn a_detach_and_a_sync_of_the_same_links_wait_for_one_another_in_turn() {
    let mut lab = lab_with("enable_indexscan = off").await;
    lab.execute(TAGS).await;
    lab.execute(
        "DELETE FROM post_tag; INSERT INTO post_tag VALUES (100, 3, 1, 0, false, NULL), \
         (100, 2, 1, 0, false, NULL), (100, 1, 1, 0, false, NULL); \
         CREATE FUNCTION slow() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN PERFORM pg_sleep(0.2); RETURN OLD; END $$; \
         CREATE TRIGGER slow BEFORE DELETE ON post_tag FOR EACH ROW EXECUTE FUNCTION slow()",
    )
    .await;
    let database = crate::lab::database_of(lab.url());
    for plan in ["enable_bitmapscan", "enable_indexonlyscan"] {
        let off = format!(r#"ALTER DATABASE "{database}" SET {plan} = off"#);
        lab.execute(&off).await;
    }
    let detach = async { Repo::detach(Post::tags, 100, [1, 2, 3]).await };
    let detach = tokio::spawn(unit(lab.pool(), editor(), detach));
    lab.until_true(
        "EXISTS (SELECT FROM pg_stat_activity \
         WHERE datname = current_database() AND wait_event = 'PgSleep')",
    )
    .await;
    let sync = async {
        let links = [1, 2, 3].map(|tag| Link::to(tag).set(PostTag::position, 0));
        Repo::sync(Post::tags, 100, links).await
    };
    let synced = unit(lab.pool(), editor(), sync).await.expect("synced");
    assert_eq!(detach.await.expect("run").expect("unlinked"), 3);
    assert_eq!(tags(&synced.attached), [(1, 0), (2, 0), (3, 0)]);
}

#[column_enum(type = "mood")]
enum Mood {
    Calm,
    Loud,
}

#[column_group]
struct Spot {
    room: String,
    shelf: Option<i32>,
}

#[entity]
struct Reader {
    id: i64,
    books: BelongsToMany<Book, Loan>,
}

#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
#[entity]
struct Book {
    id: i64,
}

/// A link that holds a column of each type.
#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
#[entity]
struct Loan {
    #[column(key)]
    reader_id: i64,
    reader: BelongsTo<Reader>,
    #[column(key)]
    book_id: i64,
    book: BelongsTo<Book>,
    tiny: Option<i8>,
    small: Option<i16>,
    medium: Option<i32>,
    yes: Option<bool>,
    near: Option<f32>,
    exact: Option<f64>,
    host: Option<IpAddr>,
    price: Option<Decimal>,
    day: Option<Date>,
    hour: Option<Time>,
    local: Option<LocalDateTime>,
    at: Option<Timestamp>,
    bytes: Option<Vec<u8>>,
    token: Option<Uuid>,
    name: Option<String>,
    secret: Option<Secret<String>>,
    mood: Option<Mood>,
    held: Option<Json<serde_json::Value>>,
    large: Option<Json<u128>>,
    spot: Option<Spot>,
    names: Option<Vec<String>>,
    prices: Option<Vec<Decimal>>,
    moods: Option<Vec<Mood>>,
    note: Option<String>,
}

const LOANS: &str = "\
CREATE TYPE mood AS ENUM ('calm', 'loud');
CREATE TABLE reader (id bigint PRIMARY KEY); CREATE TABLE book (id bigint PRIMARY KEY);
CREATE TABLE loan (reader_id bigint REFERENCES reader, book_id bigint REFERENCES book, tiny int2,
    small int2, medium int4, yes bool, near float4, exact float8, host inet, price numeric, day date,
    hour time, local timestamp, at timestamptz, bytes bytea, token uuid, name varchar(20), secret text, mood mood,
    held jsonb, large jsonb, spot_room text, spot_shelf int4, names text[], prices numeric[],
    moods mood[], note text, PRIMARY KEY (reader_id, book_id));
INSERT INTO reader VALUES (1); INSERT INTO book VALUES (1);";

/// Whoever may only read a link says of it what stands, in any words of its own.
#[tokio::test]
async fn a_value_of_any_type_given_as_it_stands_is_not_written() {
    let mut lab = Lab::new().await;
    lab.execute(LOANS).await;
    macro_rules! twice {
        ($($column:ident: $first:expr, $again:expr;)+) => {{
            let link = || Link::<i64, Loan, _>::to(1);
            let made = link()$(.set(Loan::$column, $first))+;
            let made = unit(lab.pool(), For::Job, async {
                Repo::<Reader>::unscoped().attach(Reader::books, 1, [made]).await
            });
            made.await.expect("a link");
            let mut written = Vec::new();
            $(
                let reader = For::Caller(ability(|rules| {
                    rules.can(Read, (Reader, Book, Loan));
                }));
                let again = Link::to(1).set(Loan::$column, $again);
                let synced = unit(lab.pool(), reader, async {
                    Repo::sync(Reader::books, 1, [again]).await
                });
                if !synced.await.is_ok_and(|synced| synced.updated.is_empty()) {
                    written.push(stringify!($column));
                }
            )+
            written
        }};
    }
    let spot = || Spot {
        room: "a".into(),
        shelf: None,
    };
    let at = |text: &str| text.parse::<Timestamp>().expect("an instant");
    let hour = |text: &str| text.parse::<Time>().expect("an hour");
    let local = |text: &str| text.parse::<LocalDateTime>().expect("a time");
    let price = |text: &str| text.parse::<Decimal>().expect("a number");
    let json = |text: &str| serde_json::from_str::<serde_json::Value>(text).expect("a document");
    let day = "2026-01-01".parse::<Date>().expect("a day");
    let written = twice! {
        tiny: 1_i8, 1_i8;
        small: 2_i16, 2_i16;
        medium: 3, 3;
        yes: true, true;
        near: 0.1_f32, 0.1_f32;
        exact: 0.0, -0.0;
        host: IpAddr::from([127, 0, 0, 1]), IpAddr::from([127, 0, 0, 1]);
        price: price("1.50"), price("1.5");
        day: day, day;
        hour: hour("10:30:00.123456789"), hour("10:30:00.123456789");
        local: local("2026-01-01T10:30:00.123456789"), local("2026-01-01T10:30:00.123456789");
        at: at("2026-01-01T23:30:00.123456789Z"), at("2026-01-02T00:30:00.123456789+01:00");
        bytes: vec![0, 255], vec![0, 255];
        token: Uuid::nil(), Uuid::nil();
        name: "Zoé", "Zoé";
        secret: Secret::new("k3y".to_owned()), Secret::new("k3y".to_owned());
        mood: Mood::Loud, Mood::Loud;
        held: Json(json(r#"{"b": [["z", 1]], "a": 1.50, "c": "é\n", "d": 1e300}"#)),
            Json(json(r#"{"a": 1.5, "b": [["z", 1.0]], "c": "\u00e9\n", "d": 1e300}"#));
        large: Json(u128::MAX), Json(u128::MAX);
        spot: spot(), spot();
        names: vec!["a,b".to_owned()], vec!["a,b".to_owned()];
        prices: vec![price("1.50")], vec![price("1.5")];
        moods: vec![Mood::Loud, Mood::Calm], vec![Mood::Loud, Mood::Calm];
        note: None::<String>, None::<String>;
    };
    assert_eq!(written, [""; 0]);
    // The two are one float, and not one document.
    let changed = unit(lab.pool(), For::Job, async {
        let one = [Link::to(1).set(Loan::large, Json(u128::MAX - 1))];
        Repo::<Reader>::unscoped().sync(Reader::books, 1, one).await
    });
    assert_eq!(changed.await.expect("synced").updated.len(), 1);
}

/// It would be told as changed, and stand no more.
#[tokio::test]
async fn no_link_is_deleted_by_what_it_says() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute("DELETE FROM post_tag; INSERT INTO post_tag VALUES (100, 1, 1, 0, false, NULL)")
        .await;
    let posts = Repo::<Post>::unscoped;
    let said = "rows[1]: `PostTag.deleted_at` is not written: a row is met among the live ones, and this one is \
                inserted deleted: insert it alone";
    for tag in [1, 2] {
        let links = || {
            let link = |tag| {
                let link = Link::to(tag).set(PostTag::position, 0);
                link.set(PostTag::org_id, 1)
            };
            let deleted = link(tag).set(PostTag::deleted_at, Some(Timestamp::now()));
            [link(3).set(PostTag::deleted_at, None::<Timestamp>), deleted]
        };
        let met = unit(lab.pool(), For::Job, async {
            posts().sync(Post::tags, 100, links()).await
        });
        assert_eq!(refused(met.await), said);
        let met = unit(lab.pool(), For::Job, async {
            posts().attach(Post::tags, 100, links()).await
        });
        assert_eq!(refused(met.await), said);
    }
    assert_eq!(held(&mut lab, 100).await, [(1, 0, false, 1, false)]);
}

/// The links of one role, and those keyed by a column of their own, whose pair a deleted one holds too.
#[tokio::test]
async fn the_links_a_relation_holds_to_a_value_are_told_from_the_others() {
    let mut lab = Lab::new().await;
    lab.execute(PROJECTS).await;
    lab.execute("INSERT INTO seat VALUES (gen_random_uuid(), 1, 2, 9, now())")
        .await;
    let done = unit(lab.pool(), For::Job, async {
        let projects = Repo::<Project>::unscoped;
        projects().attach(Project::owners, 1, [1, 2]).await?;
        projects().attach(Project::guests, 1, [2, 3]).await?;
        let synced = projects().sync(Project::guests, 1, [3, 4]).await?;
        let of = |links: &[Membership]| -> Vec<_> {
            links
                .iter()
                .map(|link| (link.person_id, link.role))
                .collect()
        };
        assert_eq!(
            (of(&synced.attached), of(&synced.detached)),
            (vec![(4, 2)], vec![(2, 2)])
        );
        let owners = Repo::<Membership>::unscoped().filter(Membership::role.eq(1));
        assert_eq!(owners.count().await?, 2);

        let seats = [Link::to(1).set(Seat::rank, 3), Link::to(2)];
        projects().attach(Project::seats, 1, seats).await?;
        let seats = [Link::to(3).set(Seat::rank, 4), Link::to(1)];
        let synced = projects().sync(Project::seats, 1, seats).await?;
        let of = |links: &[Seat]| -> Vec<_> {
            links
                .iter()
                .map(|link| (link.person_id, link.rank))
                .collect()
        };
        assert_eq!(
            (
                of(&synced.attached),
                of(&synced.updated),
                of(&synced.detached)
            ),
            (vec![(3, 4)], vec![], vec![(2, 1)])
        );
        let gone = Repo::<Person>::unscoped().sync(Person::followers, 1, [1, 5]);
        assert_eq!(gone.await?.attached.len(), 2);
        let gone = Repo::<Person>::unscoped()
            .sync(Person::follows, 1, [5])
            .await?;
        assert_eq!((gone.attached.len(), gone.detached.len()), (1, 1));
        Ok(())
    });
    done.await.expect("written");
    let deleted: Vec<(i64,)> = lab
        .rows("SELECT rank FROM seat WHERE deleted_at IS NOT NULL")
        .await;
    assert_eq!(deleted, [(9,)]);
    for relation in [Project::late, Project::anyone, Project::guests.limit(1)] {
        for to in [vec![], vec![3]] {
            let met = unit(lab.pool(), For::Job, async {
                Repo::<Project>::unscoped()
                    .sync(relation.clone(), 1, to)
                    .await
            });
            assert_eq!(refused(met.await), ALONE);
        }
    }
}
