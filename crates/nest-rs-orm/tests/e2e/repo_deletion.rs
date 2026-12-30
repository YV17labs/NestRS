//! Covers `src/repo_deletion.rs` and `src/repo_delete_many.rs`: what a delete, and what undoes one,
//! does to the rows of its caller and to those that point to them.

use std::sync::Arc;
use std::time::Duration;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Create, Delete, Read, Update};
use nest_rs_orm::__private::{Repo, RepoError};
use nest_rs_testing::LogCapture;
use tokio::sync::Notify;

use crate::BLOG;
use crate::accounts::{ACCOUNTS, Account, ExternalAccount};
use crate::blog::{
    Author, Comment, Failed, For, NewComment, Post, Report, Vote, ability, unit, unknown,
};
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
        Repo::<Post>::unscoped().delete(120).await?;
        held(Repo::<Author>::unscoped().delete(3).await, "post", None);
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
                done(&lab, Repo::<Post>::unscoped().soft_delete(id)).await;
            }
            done(&lab, Repo::<Post>::unscoped().restore(restored[0])).await;
            let back = ids(
                &mut lab,
                "comment WHERE id IN (1, 2) AND deleted_at IS NULL",
            )
            .await;
            assert_eq!(back, [0; 0], "{deleted:?}, then {restored:?}");
            done(&lab, Repo::<Post>::unscoped().restore(restored[1])).await;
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
        let deleted = Repo::<Post>::unscoped().soft_delete_many(both());
        assert_eq!(done(&lab, deleted.into_future()).await, 2);
        for (place, id) in restored.iter().enumerate() {
            done(&lab, Repo::<Post>::unscoped().restore(*id)).await;
            let back = ids(
                &mut lab,
                "comment WHERE id IN (1, 2) AND deleted_at IS NULL",
            )
            .await;
            assert_eq!(back.len(), 2 * place, "{restored:?}");
        }
        let left = Repo::<Post>::unscoped().restore_many(both() & Post::deleted_at.is_not_null());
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
            Repo::<Author>::unscoped().soft_delete(3).await,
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

    // 1 is taken with the post it holds, two cascades down, and 2 stands on another. An erase is
    // refused by either: the server asks before its last cascade.
    lab.execute(
        "INSERT INTO report (id, comment_id, post_id) VALUES (1, 1300, 130), (2, 1100, 130)",
    )
    .await;
    for erased in [false, true] {
        let refused = unit(lab.pool(), For::Job, async {
            if erased {
                Repo::<Report>::unscoped().delete(2).await?;
                held(Repo::<Post>::unscoped().delete(130).await, "report", None);
            } else {
                let refused = Repo::<Post>::unscoped().soft_delete(130).await;
                held(refused, "report", Some("post_id"));
            }
            Ok(())
        });
        assert!(matches!(refused.await, Err(Failed::Unit(_))));
    }

    done(&lab, async {
        Repo::<Report>::unscoped().soft_delete(2).await?;
        for id in [130, 230] {
            Repo::<Post>::unscoped().soft_delete(id).await?;
        }
        Repo::<Author>::unscoped().soft_delete(3).await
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
        Repo::<Vote>::unscoped().soft_delete((110, 1)).await?;
        Repo::<Vote>::unscoped().restore((110, 1)).await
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
                    Repo::<Post>::unscoped().restore(130).await,
                    table,
                    Some("author_id"),
                ),
                _ => held(
                    Repo::<Comment>::unscoped().restore(1300).await,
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
        Repo::<Author>::unscoped().restore(3).await?;
        Repo::<Post>::unscoped().restore(130).await
    })
    .await;
    // Its key was emptied for good.
    assert!(
        ids(&mut lab, "comment WHERE pinned_by = 3")
            .await
            .is_empty()
    );
}

/// The server, told that no row is live, would read its whole list again for each it finds.
#[tokio::test]
async fn as_many_rows_as_there_are_come_back_by_a_list_the_server_reads_once() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "DELETE FROM comment;
         INSERT INTO comment (org_id, post_id, body) SELECT 1, 110, 'a' FROM generate_series(1, 20000)",
    )
    .await;
    done(&lab, Repo::<Post>::unscoped().soft_delete(110)).await;
    lab.execute("ANALYZE").await;
    lab.tell_plans().await;
    let logs = LogCapture::install();
    done(&lab, Repo::<Post>::unscoped().restore(110)).await;
    let told = logs.events();
    let plans = told
        .iter()
        .filter(|event| event.target == "sqlx::postgres::notice");
    let read: Vec<&str> = plans
        .flat_map(|plan| plan.message.lines())
        .filter(|line| line.contains("Function Scan") && line.contains("loops="))
        .collect();
    assert!(!read.is_empty(), "the server told a plan reading its list");
    assert!(
        read.iter().all(|line| line.contains("loops=1)")),
        "each list is read once: {read:#?}"
    );
    let live = "(SELECT count(*) FROM comment WHERE post_id = 110 AND deleted_at IS NULL) = 20000";
    assert!(lab.is(live).await);
}

/// Its module need not be one the app imports, whose tables alone the boot compares.
#[tokio::test]
async fn a_delete_names_the_entity_pointing_to_its_rows_that_has_no_table() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("DROP TABLE vote").await;
    let refused = unit(
        lab.pool(),
        For::Job,
        Repo::<Post>::unscoped().soft_delete(110),
    );
    let Err(Failed::Repo(refused)) = refused.await else {
        panic!("its votes are nowhere");
    };
    let said = r#"the entity `Vote` has no table "vote" in the database"#;
    let printed = nest_rs_core::error_message(&refused);
    assert!(printed.contains(said), "{printed}");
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
        let every = Repo::<Author>::unscoped().soft_delete_many(Author::id.gt(0));
        held(every.await, "post", Some("author_id"));
        Ok(())
    });
    assert!(matches!(refused.await, Err(Failed::Unit(_))));
    assert_eq!(
        ids(&mut lab, "author WHERE deleted_at IS NULL").await,
        [1, 3, 5]
    );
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

/// Each write that gives a comment to the post 110, the one it met included.
async fn put_on_110(write: usize) -> Result<(), RepoError> {
    let late = Repo::<Comment>::insert(NewComment {
        post_id: 110,
        reply_to: None,
        pinned_by: None,
        body: "late".into(),
    });
    // 1300 is on the post 130.
    let moved = || Repo::<Comment>::update_many(Comment::id.eq(1300)).set(Comment::post_id, 110);
    match write {
        0 => late.await.map(drop),
        1 => {
            let moved = Repo::<Comment>::update(1300).set(Comment::post_id, 110);
            moved.await.map(drop)
        }
        2 => moved().await.map(drop),
        _ => {
            let first = moved().order_by(Comment::id.asc()).limit(1);
            first.await.map(drop)
        }
    }
}

/// The foreign key would let each in: the post is there, and deleted.
#[tokio::test]
async fn no_row_is_put_on_one_as_it_is_deleted() {
    for (write, kept) in [(0, false), (1, false), (2, false), (3, false), (0, true)] {
        let mut lab = Lab::holding(BLOG).await;
        let (stamped, settle) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let deleted = tokio::spawn({
            let (pool, stamped, settle) = (lab.pool(), stamped.clone(), settle.clone());
            async move {
                let deleted = unit(pool, ada(), async {
                    Repo::<Post>::soft_delete(110).await?;
                    stamped.notify_one();
                    settle.notified().await;
                    // Undone, the post is live again.
                    match kept {
                        true => Err(RepoError::NotFound),
                        false => Ok(()),
                    }
                });
                deleted.await
            }
        });
        let first = tokio::time::timeout(Duration::from_secs(20), stamped.notified()).await;
        first.expect("the post is stamped");
        let pool = lab.pool();
        let put = tokio::spawn(async move {
            let writer = For::Caller(ability(|rules| {
                let mut org = rules.tenant(1);
                org.can(Read, (Post, Comment));
                org.can((Create, Update), Comment);
            }));
            let put = unit(pool, writer, async {
                let put = put_on_110(write).await;
                if kept {
                    return put;
                }
                assert_eq!(unknown(put), ["post_id"]);
                Ok(())
            });
            put.await
        });
        waiting(&mut lab).await;
        settle.notify_one();
        assert_eq!(answer(deleted).await.is_ok(), !kept);
        assert_eq!(answer(put).await.is_ok(), kept, "{write}");
        let live = "comment JOIN post ON post.id = post_id \
                    WHERE comment.deleted_at IS NULL AND post.deleted_at IS NOT NULL AND post_id = 110";
        let live: Vec<(i64,)> = lab.rows(&format!("SELECT count(*) FROM {live}")).await;
        assert_eq!(live, [(0,)], "{write}");
    }
}

/// Rows are followed by the column each relation points to, whichever entity they are deleted by.
#[tokio::test]
async fn what_points_to_a_row_follows_it_by_the_key_it_points_to_and_no_other() {
    let holder = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can((Read, Delete), (Account, ExternalAccount));
        }))
    };
    let live = "session WHERE deleted_at IS NULL UNION ALL SELECT id FROM badge \
                WHERE deleted_at IS NULL UNION ALL SELECT id FROM device WHERE account_id IS NOT NULL";
    for by_its_own_key in [true, false] {
        let mut lab = Lab::new().await;
        lab.execute(ACCOUNTS).await;
        let kept = unit(lab.pool(), holder(), async {
            match by_its_own_key {
                true => Repo::<Account>::soft_delete(1).await,
                false => Repo::<ExternalAccount>::soft_delete(2).await,
            }
        });
        kept.await.expect("an account of theirs");
        assert_eq!(ids(&mut lab, live).await, [20, 21, 22]);

        // The parent of the account, which its other entity says nothing of, is gone.
        lab.execute("UPDATE region SET deleted_at = now()").await;
        let pool = lab.pool();
        let restored = async || {
            let back = unit(pool.clone(), holder(), async {
                match by_its_own_key {
                    true => Repo::<Account>::restore(1).await.map(drop),
                    false => Repo::<ExternalAccount>::restore(2).await.map(drop),
                }
            });
            back.await
        };
        let refused = restored().await;
        assert!(
            matches!(
                refused,
                Err(Failed::Repo(RepoError::ForeignKeyViolation(_)))
            ),
            "{refused:?}"
        );
        lab.execute("UPDATE region SET deleted_at = NULL").await;
        restored().await.expect("nothing holds it");
        // A key emptied stays so.
        assert_eq!(ids(&mut lab, live).await, [10, 11, 20, 21, 22]);

        let held_back = unit(lab.pool(), holder(), async {
            match by_its_own_key {
                true => Repo::<Account>::soft_delete(3).await,
                false => Repo::<ExternalAccount>::soft_delete(4).await,
            }
        });
        match held_back.await {
            Err(Failed::Repo(refused)) => {
                held(Err::<(), _>(refused), "invoice", Some("account_id"))
            }
            other => panic!("its invoice holds it: {other:?}"),
        };
        // Erased, the foreign keys follow them.
        let erased = unit(lab.pool(), holder(), async {
            match by_its_own_key {
                true => Repo::<Account>::delete(1).await,
                false => Repo::<ExternalAccount>::delete(2).await,
            }
        });
        erased.await.expect("an account of theirs");
        assert_eq!(ids(&mut lab, live).await, [20, 21, 22]);
    }
}
