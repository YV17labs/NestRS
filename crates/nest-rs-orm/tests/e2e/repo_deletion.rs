//! Covers `src/repo_deletion.rs` and `src/repo_delete_many.rs`: what a delete, and what undoes one,
//! does to the rows of its caller and to those that point to them.

use std::sync::Arc;
use std::time::Duration;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Delete, Read};
use nest_rs_orm::__private::{Repo, RepoError};
use tokio::sync::Notify;

use crate::BLOG;
use crate::blog::{Author, Comment, Failed, For, Post, Vote, ability, unit};
use crate::lab::Lab;

/// One of org 1, who deletes the posts of its authors no one banned, and its comments.
fn ada() -> For {
    For::Caller(ability(rules))
}

fn rules(rules: &mut RowRules<'_>) {
    let mut org = rules.tenant(1);
    org.can(Read, (Post, Author));
    org.can(Delete, Post)
        .when(Post::author.has(Author::banned.eq(false)));
    org.can(Delete, Comment);
}

/// What `body` answers for no one in particular, kept.
async fn done<T: Send>(lab: &Lab, body: impl Future<Output = Result<T, RepoError>> + Send) -> T {
    let kept = unit(lab.pool(), For::Job, body).await;
    kept.expect("what a job may do")
}

/// The ids of `rows`, a table and what it is filtered by.
async fn ids(lab: &mut Lab, rows: &str) -> Vec<i64> {
    let ids = format!("SELECT id FROM {rows} ORDER BY id");
    let ids: Vec<(i64,)> = lab.rows(&ids).await;
    ids.into_iter().map(|(id,)| id).collect()
}

/// Every comment: since when it is deleted, and what it points to.
async fn comments(lab: &mut Lab) -> Vec<(i64, Option<String>, Option<i64>, Option<i64>)> {
    lab.rows("SELECT id, deleted_at::text, reply_to, pinned_by FROM comment ORDER BY id")
        .await
}

/// That a foreign key of `table`, its `column`, refuses `answer`.
#[track_caller]
fn held<T>(answer: Result<T, RepoError>, table: &str, column: Option<&str>) -> String {
    match answer.map(drop) {
        Err(RepoError::ForeignKeyViolation(said)) => {
            assert_eq!((said.table(), said.column()), (Some(table), column));
            said.to_string()
        }
        other => panic!("a foreign key: {other:?}"),
    }
}

#[tokio::test]
async fn a_delete_erases_a_row_of_its_callers_and_says_nothing_of_any_other() {
    let mut lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), ada(), async {
        // One live, and one a soft delete stamped.
        Repo::<Post>::delete(110).await?;
        Repo::<Post>::delete(111).await?;
        // One of org 2, those of a deleted author and of a banned one, and two that are not.
        for id in [210, 120, 150, 110, 999] {
            let none = Repo::<Post>::delete(id).await;
            assert!(matches!(none, Err(RepoError::NotFound)), "{id}: {none:?}");
        }
        Ok(())
    });
    kept.await.expect("a row not found ends no unit");
    let left = ids(&mut lab, "post WHERE id IN (110, 111, 120, 150, 210)").await;
    assert_eq!(left, [120, 150, 210]);
    // Whosever they are, the foreign key takes the comments on them.
    assert!(
        ids(&mut lab, "comment WHERE post_id < 120 AND post_id > 109")
            .await
            .is_empty()
    );

    let refused = unit(lab.pool(), For::Job, async {
        Repo::<Post>::delete_unscoped(120).await?;
        held(Repo::<Author>::delete_unscoped(3).await, "post", None);
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    assert_eq!(ids(&mut lab, "post WHERE id = 120").await, [120]);
}

#[tokio::test]
async fn a_soft_delete_takes_what_cascades_from_its_row_and_a_restore_gives_those_alone_back() {
    let mut lab = Lab::holding(BLOG).await;
    // On 110, 1100 and 1102 are live, and 1101 and 1103 were deleted before. 1, 2 and 3 answer one
    // another down from 1102, two of them on another post, and 4 and 5 each other.
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, reply_to, body) VALUES
             (1, 2, 110, 1102, 'a'), (2, 1, 130, 1, 'b'), (3, 1, 130, 2, 'c'),
             (4, 1, 110, NULL, 'd'), (5, 1, 110, 4, 'e');
         UPDATE comment SET reply_to = 5 WHERE id = 4",
    )
    .await;
    let before = comments(&mut lab).await;
    let kept = unit(lab.pool(), ada(), async {
        Repo::<Post>::soft_delete(110).await?;
        for id in [210, 120, 150, 999] {
            let none = Repo::<Post>::soft_delete(id).await;
            assert!(matches!(none, Err(RepoError::NotFound)), "{id}: {none:?}");
        }
        assert!(Repo::<Post>::find_by_id(110).await?.is_none());
        Ok(())
    });
    kept.await.expect("a row not found ends no unit");
    let taken = "comment WHERE deleted_at = \
                 (SELECT deleted_at FROM post WHERE id = 110 AND deleted_at = updated_at)";
    assert_eq!(ids(&mut lab, taken).await, [1, 2, 3, 4, 5, 1100, 1102]);
    let deleted = comments(&mut lab).await;

    let kept = unit(lab.pool(), ada(), async {
        // It is left as it stands.
        Repo::<Post>::soft_delete(110).await
    });
    kept.await.expect("one deleted already");
    assert_eq!(ids(&mut lab, taken).await, [1, 2, 3, 4, 5, 1100, 1102]);
    assert_eq!(comments(&mut lab).await, deleted);

    let kept = unit(lab.pool(), ada(), async {
        let post = Repo::<Post>::restore(110).await?;
        assert_eq!((post.id, post.deleted_at), (110, None));
        let again = Repo::<Post>::restore(110).await?;
        assert_eq!(again.updated_at, post.updated_at);
        for id in [211, 121, 151, 999] {
            let none = Repo::<Post>::restore(id).await;
            assert!(matches!(none, Err(RepoError::NotFound)), "{id}: {none:?}");
        }
        Ok(())
    });
    kept.await.expect("a post of theirs");
    assert_eq!(comments(&mut lab).await, before);
}

#[tokio::test]
async fn a_grant_on_the_deleted_rows_alone_gives_one_back() {
    let lab = Lab::holding(BLOG).await;
    let keeper = ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Delete, Post).when(Post::deleted_at.is_not_null());
    });
    let kept = unit(lab.pool(), For::Caller(keeper), async {
        let live = Repo::<Post>::soft_delete(110).await;
        assert!(matches!(live, Err(RepoError::NotFound)), "{live:?}");
        // Its author, `ada`, stands.
        Repo::<Post>::restore(111).await
    });
    let post = kept.await.expect("one deleted");
    assert_eq!((post.id, post.deleted_at), (111, None));
}

/// 1 is on the post 110 and answers 1300, on the post 130; 2 answers it on 110.
#[tokio::test]
async fn a_row_two_deletes_take_comes_back_once_both_are_undone() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO comment (id, org_id, post_id, reply_to, body) VALUES
             (1, 1, 110, 1300, 'an answer'), (2, 1, 110, 1, 'one to it')",
    )
    .await;
    let before = comments(&mut lab).await;
    for deleted in [[110, 130], [130, 110]] {
        for restored in [[110, 130], [130, 110]] {
            for id in deleted {
                done(&lab, Repo::<Post>::soft_delete_unscoped(id)).await;
            }
            done(&lab, Repo::<Post>::restore_unscoped(restored[0])).await;
            let back = ids(
                &mut lab,
                "comment WHERE id IN (1, 2) AND deleted_at IS NULL",
            )
            .await;
            assert_eq!(back, [0; 0], "{deleted:?}, then {restored:?}");
            done(&lab, Repo::<Post>::restore_unscoped(restored[1])).await;
            assert_eq!(
                comments(&mut lab).await,
                before,
                "{deleted:?}, {restored:?}"
            );
        }
    }
    // One call deletes both, and each comes back alone, or with the other.
    let both = || Post::id.eq(110) | Post::id.eq(130);
    for restored in [&[110, 130][..], &[130, 110], &[]] {
        let deleted = Repo::<Post>::soft_delete_many_unscoped(both());
        assert_eq!(done(&lab, deleted.into_future()).await, 2);
        for (place, id) in restored.iter().enumerate() {
            done(&lab, Repo::<Post>::restore_unscoped(*id)).await;
            let back = ids(
                &mut lab,
                "comment WHERE id IN (1, 2) AND deleted_at IS NULL",
            )
            .await;
            assert_eq!(back.len(), 2 * place, "{restored:?}");
        }
        let left = Repo::<Post>::restore_many_unscoped(both() & Post::deleted_at.is_not_null());
        let left = done(&lab, left.into_future()).await;
        assert_eq!(left, 2 - restored.len() as u64);
        assert_eq!(comments(&mut lab).await, before, "{restored:?}");
    }
}

#[tokio::test]
async fn a_row_another_points_to_is_held_or_let_go_as_its_key_says() {
    let mut lab = Lab::holding(BLOG).await;
    // 130 and 230 are posts of 3's. 1100 is live, and 1101 deleted.
    lab.execute(
        "UPDATE comment SET pinned_by = 3 WHERE id IN (1100, 1101);
         INSERT INTO vote VALUES (110, 1), (110, 3), (110, 4)",
    )
    .await;
    let refused = unit(lab.pool(), For::Job, async {
        let said = held(
            Repo::<Author>::soft_delete_unscoped(3).await,
            "post",
            Some("author_id"),
        );
        assert_eq!(
            said,
            "a row of `post` points to it by `author_id`: delete that one first"
        );
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    assert_eq!(
        ids(&mut lab, "comment WHERE pinned_by = 3").await,
        [1100, 1101]
    );

    // One that a cascade would take with it holds a row all the same.
    let report = "INSERT INTO report (id, comment_id, post_id) VALUES (1, 1300, 130)";
    lab.execute(report).await;
    let refused = unit(lab.pool(), For::Job, async {
        let refused = Repo::<Post>::soft_delete_unscoped(130).await;
        held(refused, "report", Some("post_id"));
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));

    done(&lab, async {
        Repo::<Comment>::soft_delete_unscoped(1300).await?;
        for id in [130, 230] {
            Repo::<Post>::soft_delete_unscoped(id).await?;
        }
        Repo::<Author>::soft_delete_unscoped(3).await
    })
    .await;
    assert!(
        ids(&mut lab, "report WHERE deleted_at IS NULL")
            .await
            .is_empty()
    );
    assert!(
        ids(&mut lab, "comment WHERE pinned_by = 3")
            .await
            .is_empty()
    );

    // The vote of 3's went with them, and another on the same post is its own to give back, whatever
    // was written there by hand: 4 is deleted, and their vote is not.
    done(&lab, async {
        Repo::<Vote>::soft_delete_unscoped((110, 1)).await?;
        Repo::<Vote>::restore_unscoped((110, 1)).await
    })
    .await;
    assert!(
        lab.is("(SELECT array_agg(author_id ORDER BY author_id) FROM vote WHERE deleted_at IS NULL) = '{1,4}'")
            .await
    );

    // A row points to no deleted one, whatever its key says of it.
    for (restored, table, said) in [
        (
            "a post",
            "post",
            "a row given back points by `author_id` to a deleted one of `author`",
        ),
        (
            "its comment",
            "comment",
            "a row given back points by `post_id` to a deleted one of `post`",
        ),
    ] {
        let refused = unit(lab.pool(), For::Job, async {
            let refused = match table {
                "post" => held(
                    Repo::<Post>::restore_unscoped(130).await,
                    table,
                    Some("author_id"),
                ),
                _ => held(
                    Repo::<Comment>::restore_unscoped(1300).await,
                    table,
                    Some("post_id"),
                ),
            };
            assert_eq!(
                refused,
                format!("{said}: restore that one first"),
                "{restored}"
            );
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }
    done(&lab, async {
        Repo::<Author>::restore_unscoped(3).await?;
        Repo::<Post>::restore_unscoped(130).await
    })
    .await;
    // Its key was emptied for good.
    assert!(
        ids(&mut lab, "comment WHERE pinned_by = 3")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn many_rows_are_deleted_or_none_and_given_back_as_many_as_are_asked() {
    let mut lab = Lab::holding(BLOG).await;
    let live = "post WHERE deleted_at IS NULL AND org_id = 1";
    let every = || Post::id.gt(0);
    let counted = unit(lab.pool(), ada(), async {
        // 110 and 130 have an author who stands, of whatever org; 111 and 131 were deleted.
        let stamped = Repo::<Post>::soft_delete_many(every()).await?;
        let last = Repo::<Post>::restore_many(every());
        let last = last.order_by(Post::id.desc()).limit(3).await?;
        let erased = Repo::<Post>::delete_many(Post::id.gt(130)).await?;
        let first = Repo::<Post>::delete_many(every());
        let first = first.order_by(Post::id.asc()).limit(1).await?;
        Ok((stamped, last, erased, first))
    });
    assert_eq!(counted.await.expect("counts"), (2, 3, 1, 1));
    // 131, 130 and 111 are back, 131 is erased, and so is 110, deleted still.
    assert_eq!(ids(&mut lab, live).await, [100, 111, 120, 130, 140, 150]);
    assert!(
        ids(&mut lab, "post WHERE id IN (110, 131)")
            .await
            .is_empty()
    );

    // 1 and 3 have posts, and 5 has one; 2 and 4 are deleted already.
    let refused = unit(lab.pool(), For::Job, async {
        let every = Repo::<Author>::soft_delete_many_unscoped(Author::id.gt(0));
        held(every.await, "post", Some("author_id"));
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    assert_eq!(
        ids(&mut lab, "author WHERE deleted_at IS NULL").await,
        [1, 3, 5]
    );
}

/// A role that may create in a schema of the app's search path leaves there what Postgres finds
/// nearer than its own (CVE-2018-1058).
#[tokio::test]
async fn what_a_delete_calls_is_the_servers_own() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "CREATE SCHEMA nearer;
         CREATE FUNCTION nearer.unnest(bigint[]) RETURNS SETOF bigint LANGUAGE sql
             AS 'SELECT NULL::bigint';
         CREATE FUNCTION nearer.unnest(timestamptz[]) RETURNS SETOF timestamptz LANGUAGE sql
             AS 'SELECT NULL::timestamptz';
         DO $$ BEGIN
             EXECUTE format('ALTER DATABASE %I SET search_path = nearer, public',
                            current_database());
         END $$",
    )
    .await;
    let kept = unit(lab.pool(), ada(), async {
        Repo::<Post>::soft_delete(110).await?;
        Repo::<Post>::restore(110).await?;
        Ok(())
    });
    kept.await.expect("a post of theirs");
    let live = "comment WHERE post_id = 110 AND deleted_at IS NULL";
    assert_eq!(ids(&mut lab, live).await, [1100, 1102]);
    let refused = unit(lab.pool(), ada(), async {
        // Of 111, which is deleted.
        let back = Repo::<Comment>::restore(1111).await;
        held(back, "comment", Some("post_id"));
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
}

/// Wait until a session of `lab`'s waits for the lock of another.
async fn waiting(lab: &mut Lab) {
    lab.until_true(
        "SELECT count(*) = 1 FROM pg_stat_activity WHERE datname = current_database() \
         AND wait_event_type = 'Lock'",
    )
    .await;
}

/// What a task of a test's own answers, which nothing keeps waiting any more.
async fn answer<T>(task: tokio::task::JoinHandle<T>) -> T {
    let answer = tokio::time::timeout(Duration::from_secs(20), task).await;
    answer.expect("it is let go").expect("it runs")
}

#[tokio::test]
async fn a_row_written_as_the_one_it_points_to_is_deleted_goes_with_it() {
    let mut lab = Lab::holding(BLOG).await;
    let mut other = lab.session().await;
    let insert =
        "BEGIN; INSERT INTO comment (id, org_id, post_id, body) VALUES (1, 1, 110, 'late')";
    crate::lab::run(&mut other, insert).await;
    let pool = lab.pool();
    let deleted =
        tokio::spawn(async move { unit(pool, ada(), Repo::<Post>::soft_delete(110)).await });
    waiting(&mut lab).await;
    crate::lab::run(&mut other, "COMMIT").await;
    answer(deleted).await.expect("a post of theirs");
    let live = "comment WHERE post_id = 110 AND deleted_at IS NULL";
    assert!(ids(&mut lab, live).await.is_empty());
}

#[tokio::test]
async fn a_row_is_not_given_back_as_the_one_it_points_to_is_deleted() {
    let mut lab = Lab::holding(BLOG).await;
    let (stamped, settle) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let deleted = tokio::spawn({
        let (pool, stamped, settle) = (lab.pool(), stamped.clone(), settle.clone());
        async move {
            let deleted = unit(pool, ada(), async {
                Repo::<Post>::soft_delete(110).await?;
                stamped.notify_one();
                settle.notified().await;
                Ok(())
            });
            deleted.await
        }
    });
    let first = tokio::time::timeout(Duration::from_secs(20), stamped.notified()).await;
    first.expect("the post is stamped");
    // 1101 was deleted before the post was, and points to it.
    let pool = lab.pool();
    let restored = tokio::spawn(async move {
        let restored = unit(pool, ada(), async {
            held(
                Repo::<Comment>::restore(1101).await,
                "comment",
                Some("post_id"),
            );
            Ok(())
        });
        restored.await
    });
    waiting(&mut lab).await;
    settle.notify_one();
    answer(deleted).await.expect("a post of theirs");
    assert!(matches!(answer(restored).await, Err(Failed::Unit(_))));
    let live = "comment WHERE post_id = 110 AND deleted_at IS NULL";
    assert!(ids(&mut lab, live).await.is_empty());
}
