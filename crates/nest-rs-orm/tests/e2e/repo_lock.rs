//! Covers `src/repo_lock.rs`: what a row read under a lock keeps others from, and until when.

use futures_util::future::try_join_all;
use nest_rs_authz::{Delete, Read, Update};
use nest_rs_database::__private::{Condition, DatabaseConfig, DatabasePool, Writable};
use nest_rs_database::{TransactionPolicy, atomic};
use nest_rs_orm::__private::{Diagnostics, Repo, RepoError, RepoSelect};
use nest_rs_orm_macros::{entity, expression};
use sqlx::postgres::PgConnection;

use crate::BLOG;
use crate::blog::{Author, Comment, Failed, For, Post, ability, unit, unit_under};
use crate::lab::{Lab, run};
use crate::repo_aggregate::{sales, seller, shopkeeper};
use crate::repo_chunks::{WAITS_FOR_A_LOCK, pool_of};
use crate::repo_select::posts_of;
use crate::sales::{SALES, Sale};

#[entity]
struct Purse {
    #[expect(dead_code, reason = "a row is read whole")]
    id: i64,
    coins: i64,
}

#[tokio::test]
async fn a_row_read_to_be_written_is_written_by_one_at_a_time() {
    let mut lab = Lab::new().await;
    lab.execute(
        "CREATE TABLE purse (id bigint PRIMARY KEY, coins bigint NOT NULL);
         INSERT INTO purse VALUES (1, 0)",
    )
    .await;
    let pool = lab.pool();
    let one_more = || {
        unit(pool.clone(), For::Job, async {
            let purse = Repo::<Purse>::unscoped().for_update().find_by_id(1).await?;
            let coins = purse.expect("the purse").coins + 1;
            let purse = Repo::<Purse>::unscoped().update(1);
            purse.set(Purse::coins, coins).await.map(drop)
        })
    };
    let written = try_join_all((0..20).map(|_| one_more())).await;
    written.expect("each of them");
    assert!(lab.is("(SELECT coins FROM purse) = 20").await);
}

/// One who reads org 1, and writes its posts.
fn editor() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, (Author, Post, Comment));
        org.can((Update, Delete), Post);
    }))
}

/// The posts of org 1 another transaction may lock so now.
async fn free(lab: &mut Lab, lock: &str) -> Vec<i64> {
    let query = format!(
        "SELECT id FROM post WHERE org_id = 1 AND deleted_at IS NULL ORDER BY id \
         FOR {lock} SKIP LOCKED"
    );
    let ids: Vec<(i64,)> = lab.rows(&query).await;
    ids.into_iter().map(|(id,)| id).collect()
}

const POSTS: [i64; 6] = [100, 110, 120, 130, 140, 150];

#[tokio::test]
async fn a_row_is_held_from_who_writes_it_and_from_no_one_else() {
    let mut lab = Lab::holding(BLOG).await;
    let pool = lab.pool();
    let of_ada = || Repo::<Post>::scoped(Read).filter(Post::author_id.eq(1));
    let kept = unit(pool.clone(), editor(), async {
        assert_eq!(of_ada().for_update().all().await?.len(), 1);
        // It is read, and pointed to by a comment another inserts.
        assert_eq!(free(&mut lab, "KEY SHARE").await, POSTS);
        let read = unit(pool.clone(), editor(), Repo::<Post>::find_by_id(110)).await;
        assert!(read.expect("a row").is_some());
        lab.execute("INSERT INTO comment (id, org_id, post_id, body) VALUES (1, 1, 110, 'said')")
            .await;
        assert_eq!(free(&mut lab, "SHARE").await, [100, 120, 130, 140, 150]);
        Ok(())
    });
    kept.await.expect("a row held");
    assert_eq!(free(&mut lab, "UPDATE").await, POSTS, "as it ended");
    let kept = unit(pool.clone(), editor(), async {
        assert_eq!(of_ada().for_share().all().await?.len(), 1);
        // Another holds it so too.
        assert_eq!(free(&mut lab, "SHARE").await, POSTS);
        let free = free(&mut lab, "NO KEY UPDATE").await;
        assert_eq!(free, [100, 120, 130, 140, 150]);
        Ok(())
    });
    kept.await.expect("a row held");
}

#[tokio::test]
async fn a_lock_goes_with_its_atomic() {
    let mut lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), editor(), async {
        let held = |id| Repo::<Post>::scoped(Update).for_update().find_by_id(id);
        let undone = atomic(async {
            assert!(held(110).await?.is_some());
            assert_eq!(free(&mut lab, "UPDATE").await.len(), 5);
            Err::<(), _>(RepoError::NotFound)
        });
        assert!(matches!(undone.await, Err(RepoError::NotFound)));
        assert_eq!(free(&mut lab, "UPDATE").await, POSTS);
        atomic(async { held(120).await.map(drop) }).await?;
        assert_eq!(free(&mut lab, "UPDATE").await, [100, 110, 130, 140, 150]);
        Ok(())
    });
    kept.await.expect("what is held");
    assert_eq!(free(&mut lab, "UPDATE").await, POSTS);
}

#[tokio::test]
async fn what_is_beside_a_locked_row_is_not_locked() {
    let mut lab = Lab::holding(BLOG).await;
    let kept = unit(lab.pool(), editor(), async {
        let posts = Repo::<Post>::scoped(Read).filter(Post::author.has(Author::banned.eq(false)));
        let posts = posts.with(Post::author).with(Post::comments).for_update();
        let posts = posts.all().await?;
        let (_, author, comments) = &posts[0];
        assert!(posts.len() == 1 && author.is_some() && comments.len() == 1);
        let first = Repo::<Post>::scoped(Read).order_by(Post::id.desc());
        assert!(first.for_update().one().await?.is_some());
        let mut free = Vec::new();
        for table in ["author", "comment", "post"] {
            let query = format!("SELECT id FROM {table} FOR UPDATE SKIP LOCKED");
            let ids: Vec<(i64,)> = lab.rows(&query).await;
            free.push(ids.len());
        }
        // The two posts answered, of the twenty-four of the two orgs.
        assert_eq!(free, [5, 96, 22]);
        Ok(())
    });
    kept.await.expect("two rows held");
}

/// What `select` answers under a lock while `change`, of another session, is not committed yet.
async fn changed_meanwhile<E: Writable, R: Send + 'static>(
    lab: &mut Lab,
    of: For,
    change: &str,
    select: impl FnOnce() -> RepoSelect<E, R> + Send,
) -> Vec<R> {
    let (pool, mut other) = (lab.pool(), lab.session().await);
    run(&mut other, &format!("BEGIN; {change}")).await;
    let commits = async {
        lab.until_true(WAITS_FOR_A_LOCK).await;
        run(&mut other, "COMMIT").await;
    };
    let read = unit(pool, of, async { select().for_update().all().await });
    let (read, ()) = tokio::join!(read, commits);
    read.expect("the rows as they are")
}

#[tokio::test]
async fn a_row_changed_while_it_was_waited_for_is_answered_as_it_is() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO author (id, org_id, name) VALUES (6, 1, 'zoe'), (7, 1, 'kim');
         UPDATE post SET author_id = 6 WHERE id = 140;
         ANALYZE post; ANALYZE author",
    )
    .await;
    let posts = || Repo::<Post>::scoped(Read);
    // At the place it had, beside the author it has since.
    let read = changed_meanwhile(
        &mut lab,
        editor(),
        "UPDATE post SET title = 'Z', author_id = 6 WHERE id = 110",
        || {
            let first = posts().order_by(Post::title.asc()).limit(3);
            first.with(Post::author).with(Post::comments)
        },
    );
    let read = read.await;
    let read: Vec<_> = read
        .iter()
        .map(|(post, author, comments)| {
            let author = author.as_ref().map(|author| author.name.as_str());
            (post.id, post.title.as_str(), author, comments.len())
        })
        .collect();
    let expected = [
        (100, "Post 100", None, 1),
        (110, "Z", Some("zoe"), 1),
        // `bob` is deleted.
        (120, "Post 120", None, 1),
    ];
    assert_eq!(read, expected);
    // Left out, the next one taking its place.
    let read = changed_meanwhile(
        &mut lab,
        editor(),
        "UPDATE post SET title = 'Draft' WHERE id = 120",
        || posts().filter(Post::title.starts_with("Post")).limit(2),
    );
    assert_eq!(posts_of(&read.await), [100, 130]);
}

/// What a filter or a rule asks of the row a post points to, through the relation or of a select, is
/// asked of the one it points to since: 110 and 140 are of `zoe`, `kim` is no more banned than she
/// is, and `mal` is.
#[tokio::test]
async fn a_row_moved_while_it_was_waited_for_is_asked_of_whom_it_is_by() {
    type Banned = fn(bool) -> Condition<Post>;
    let banned: [(Banned, bool); 3] = [
        (|is| Post::author.has(Author::banned.eq(is)), true),
        (
            |is| {
                let these = Repo::<Author>::unscoped().filter(Author::banned.eq(is));
                Post::author_id.is_in(these.select(Author::id))
            },
            true,
        ),
        // No rule asks for a value of a relation.
        (|is| Post::author.select(Author::banned).eq(is), false),
    ];
    for (banned, ruled) in banned {
        let mut lab = Lab::holding(BLOG).await;
        lab.execute(
            "INSERT INTO author (id, org_id, name) VALUES (6, 1, 'zoe'), (7, 1, 'kim');
             UPDATE author SET banned = id = 5;
             UPDATE post SET author_id = 6 WHERE id IN (110, 140);
             ANALYZE post; ANALYZE author",
        )
        .await;
        let posts = || Repo::<Post>::scoped(Read);
        let to_mal = "UPDATE post SET author_id = 5 WHERE id = 110";
        let but_banned = || posts().filter(!banned(true));
        let read = changed_meanwhile(&mut lab, editor(), to_mal, but_banned);
        let read = posts_of(&read.await);
        assert!(!read.contains(&110) && read.contains(&140), "{read:?}");
        let to_kim = "UPDATE post SET author_id = 7 WHERE id = 140";
        let unbanned = || posts().filter(banned(false));
        let read = changed_meanwhile(&mut lab, editor(), to_kim, unbanned);
        let read = posts_of(&read.await);
        assert!(read.contains(&140) && !read.contains(&110), "{read:?}");
        if !ruled {
            continue;
        }
        // 140 is no more its caller's to change.
        let caller = For::Caller(ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Author);
            org.can(Update, Post).when(!banned(true));
        }));
        let to_mal = "UPDATE post SET author_id = 5 WHERE id = 140";
        let theirs = || Repo::<Post>::scoped(Update);
        let read = posts_of(&changed_meanwhile(&mut lab, caller, to_mal, theirs).await);
        assert!(!read.contains(&140) && read.contains(&120), "{read:?}");
    }
}

/// Posts a relation chose, and the titles of those answered once one is renamed.
type Chosen = (fn() -> RepoSelect<Post>, &'static [&'static str]);

/// A relation that chooses its rows says which by their key, which neither change touches.
#[tokio::test]
async fn a_row_a_bounded_relation_chose_is_answered_while_it_is_one_of_them() {
    fn posts() -> RepoSelect<Post> {
        Repo::<Post>::scoped(Read)
    }
    let chosen: [Chosen; 4] = [
        (|| posts().of(Author::latest_post, 1), &["Renamed"]),
        (|| posts().of(Author::posts.limit(5), 1), &["Renamed"]),
        (
            || {
                let titled = Author::posts.filter(Post::title.eq("Post 110"));
                posts().of(titled.limit(5), 1)
            },
            &[],
        ),
        (
            || {
                let of_org = Post::author.has(Author::org_id.eq(1));
                let renamed = Post::title.starts_with("R") & of_org;
                posts().of(Author::posts.filter(!renamed).limit(5), 1)
            },
            &[],
        ),
    ];
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("INSERT INTO author (id, org_id, name) VALUES (6, 1, 'zoe')")
        .await;
    for (place, (chosen, renamed)) in chosen.into_iter().enumerate() {
        for (change, expected) in [("author_id = 6", &[][..]), ("title = 'Renamed'", renamed)] {
            let change = format!("UPDATE post SET {change} WHERE id = 110");
            let read = changed_meanwhile(&mut lab, editor(), &change, chosen).await;
            let read: Vec<_> = read.iter().map(|post| post.title.as_str()).collect();
            assert_eq!(read, expected, "{place}: {change}");
            lab.execute("UPDATE post SET author_id = 1, title = 'Post 110' WHERE id = 110")
                .await;
        }
    }
}

/// What is computed of a row is computed of the one it is since, where it is still one of them.
#[tokio::test]
async fn a_row_that_left_while_it_was_waited_for_fails_nothing() {
    let mut lab = Lab::new().await;
    lab.execute(SALES).await;
    let share = || expression!("100 / {Sale::weight}" as i64);
    let leaves = "UPDATE sale SET org_id = 2, shop_id = 3, weight = 0 WHERE id = 2";
    for (who, left) in [
        (seller as fn() -> For, &[100, 33, 25][..]),
        (shopkeeper, &[100, 33]),
    ] {
        let read = changed_meanwhile(&mut lab, who(), leaves, || {
            let light = sales().filter(share().gt(1));
            light.order_by(share().desc()).select(share())
        });
        assert_eq!(read.await, left);
        lab.execute("UPDATE sale SET org_id = 1, shop_id = 1, weight = 2 WHERE id = 2")
            .await;
    }
}

/// Another session, holding the post 100 to write it.
async fn holder(lab: &Lab) -> PgConnection {
    let mut other = lab.session().await;
    let held = "BEGIN; SELECT 1 FROM post WHERE id = 100 FOR NO KEY UPDATE";
    run(&mut other, held).await;
    other
}

/// Whether `met` is that another holds a row, by the server's own code.
fn locked<T>(met: Result<T, RepoError>) -> bool {
    let is_code = |met: &Diagnostics| met.sqlstate() == "55P03" && met.row().is_none();
    matches!(met, Err(RepoError::Locked(met)) if is_code(&met))
}

#[tokio::test]
async fn a_row_another_holds_is_waited_for_skipped_or_refused() {
    let mut lab = Lab::holding(BLOG).await;
    let _held = holder(&lab).await;
    let posts = || Repo::<Post>::scoped(Read);
    let kept = unit(lab.pool(), editor(), async {
        let next = || posts().limit(2).for_update().skip_locked();
        assert_eq!(posts_of(&next().all().await?), [110, 120]);
        assert_eq!(next().one().await?.map(|post| post.id), Some(110));
        assert!(next().find_by_id(100).await?.is_none());
        let refused = atomic(async { posts().for_update().no_wait().all().await });
        assert!(locked(refused.await));
        let refused = atomic(async { posts().for_share().no_wait().find_by_id(100).await });
        assert!(locked(refused.await));
        // Its unit goes on, and commits.
        Repo::<Post>::update(110).set(Post::title, "Held").await
    });
    assert_eq!(kept.await.expect("a post").title, "Held");
    assert!(
        lab.is("(SELECT title FROM post WHERE id = 110) = 'Held'")
            .await
    );
    let waits = |config| unit(pool_of(&lab, config), editor(), posts().for_update().all());
    let bounded = waits(DatabaseConfig {
        statement_timeout: std::time::Duration::from_secs(1),
        ..DatabaseConfig::default()
    });
    let met = bounded.await.map(drop);
    assert!(
        matches!(met, Err(Failed::Repo(RepoError::QueryCanceled(_)))),
        "{met:?}"
    );
    let database = crate::lab::database_of(lab.url());
    let mut session = lab.session().await;
    let bound = format!(r#"ALTER DATABASE "{database}" SET lock_timeout = '50ms'"#);
    run(&mut session, &bound).await;
    let Err(Failed::Repo(met)) = waits(DatabaseConfig::default()).await else {
        panic!("it is held");
    };
    assert!(locked(Err::<(), _>(met)));
}

#[tokio::test]
async fn a_lock_needs_a_transaction() {
    const REFUSED: &str = "a lock needs a transaction, and this unit runs without one: put the read \
                           and its write in `atomic`";
    let mut lab = Lab::holding(BLOG).await;
    let pool: DatabasePool = lab.pool();
    let kept = unit_under(TransactionPolicy::Pool, pool, editor(), async {
        let posts = || Repo::<Post>::scoped(Read).for_update();
        // One no rule opens is refused so too: a wrong place shows whoever calls.
        let unopened = Repo::<Author>::scoped(Delete).for_share().all().await;
        for refused in [
            posts().all().await.map(drop),
            posts().one().await.map(drop),
            posts().find_by_id(110).await.map(drop),
            unopened.map(drop),
        ] {
            assert_eq!(refused.expect_err("no transaction").to_string(), REFUSED);
        }
        atomic(async {
            assert_eq!(posts().all().await?.len(), 6);
            assert_eq!(free(&mut lab, "UPDATE").await, [0; 0]);
            Ok(())
        })
        .await
    });
    kept.await.expect("the rows, in a block of its own");
}

/// The delete waits for the comment, whose transaction then waits for the post.
#[tokio::test]
async fn a_row_locked_then_deleted_beside_one_that_points_to_it_is_told_a_deadlock() {
    let mut lab = Lab::holding(BLOG).await;
    let mut child = lab.session().await;
    let kept = unit(lab.pool(), editor(), async {
        let post = Repo::<Post>::scoped(Read).for_update().find_by_id(110);
        assert!(post.await?.is_some());
        let inserted = "BEGIN; SET LOCAL deadlock_timeout = '1min';
             INSERT INTO comment (id, org_id, post_id, body) VALUES (1, 1, 110, 'said')";
        run(&mut child, inserted).await;
        let deleted = Repo::<Post>::delete(110);
        let locked = async {
            lab.until_true(WAITS_FOR_A_LOCK).await;
            let locks = "SELECT 1 FROM post WHERE id = 110 FOR NO KEY UPDATE; COMMIT";
            run(&mut child, locks).await;
        };
        let (deleted, ()) = tokio::join!(deleted, locked);
        deleted
    });
    let met = kept.await;
    assert!(
        matches!(met, Err(Failed::Repo(RepoError::SerializationFailure(_)))),
        "{met:?}"
    );
    let stands = "(SELECT count(*) FROM comment JOIN post ON post.id = post_id
        WHERE comment.id = 1 AND post.id = 110) = 1";
    assert!(lab.is(stands).await);
}
