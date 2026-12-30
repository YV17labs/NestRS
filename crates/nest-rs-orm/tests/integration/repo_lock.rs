//! Covers `src/repo_lock.rs`: what a lock sends, and what it refuses unsent.

use nest_rs_authz::Read;
use nest_rs_orm::__private::{Repo, RepoError, RepoLock, RepoSelect, unqualified};
use nest_rs_orm_macros::expression;

use crate::blog::{Author, Failed, For, Post, Vote, ability};
use crate::unserved;

fn posts() -> RepoSelect<Post> {
    Repo::<Post>::unscoped().limit(None)
}

/// What `lock` sends after what it reads.
async fn asked<E, R, W>(lock: RepoLock<E, R, W>) -> String
where
    E: nest_rs_database::__private::Entity,
    R: Send + 'static,
{
    let written = unserved(For::Job, async { lock.statement() });
    let written = unqualified(written.await.expect("a statement").text());
    let (_, asked) = written.split_once(" WHERE ").expect("the live rows");
    asked.to_owned()
}

/// Two that lock the same rows in two orders would each wait for the other.
#[tokio::test]
async fn a_lock_says_its_strength_and_takes_the_order_of_the_key_where_none_is_said() {
    let live = r#"t1."deleted_at" IS NULL ORDER BY t1."id" ASC"#;
    let held = asked(posts().for_update()).await;
    assert_eq!(held, format!("{live} FOR NO KEY UPDATE"));
    let held = asked(posts().for_share()).await;
    assert_eq!(held, format!("{live} FOR SHARE"));
    let held = asked(posts().limit(5).for_update().skip_locked()).await;
    let bounded = format!("{live} LIMIT $1::int8");
    assert_eq!(held, format!("{bounded} FOR NO KEY UPDATE SKIP LOCKED"));
    let held = asked(posts().for_share().no_wait()).await;
    assert_eq!(held, format!("{live} FOR SHARE NOWAIT"));
    let held = asked(posts().order_by(Post::title.desc()).for_update()).await;
    let said = r#"ORDER BY t1."title" DESC, t1."id" DESC FOR NO KEY UPDATE"#;
    assert!(held.ends_with(said), "{held}");
    let votes = Repo::<Vote>::unscoped().for_update();
    let said = r#"ORDER BY t1."post_id" ASC, t1."author_id" ASC FOR NO KEY UPDATE"#;
    let held = asked(votes).await;
    assert!(held.ends_with(said), "{held}");
}

/// PostgreSQL asks again, of a row that changed while it was waited for, what is asked of it alone,
/// and nothing of what was joined to it (`.claude/decisions/the-orm-walks-and-locks.md`).
#[tokio::test]
async fn nothing_is_joined_to_a_row_that_is_locked() {
    let latest = Author::latest_post.has(Post::id.gt(1));
    let unbanned = Post::author.has(Author::banned.eq(false) & latest);
    let written = unserved(For::Job, async {
        let posts = posts().filter(unbanned).with(Post::author);
        let posts = posts.of(Author::latest_post, 1);
        posts.for_update().statement()
    });
    let written = unqualified(written.await.expect("a statement").text());
    assert!(!written.contains("LEFT JOIN"), "{written}");
    let (asked, fenced) = (
        written.matches("SELECT 1 FROM").count(),
        written.matches(") IS TRUE").count(),
    );
    assert_eq!((asked, fenced), (3, 3), "{written}");
}

/// Its key alone says which row a relation chose, and it holds it still where it is one no more. What
/// a row can fail is asked behind what its reader reaches.
#[tokio::test]
async fn a_row_a_bounded_relation_chose_is_asked_what_it_asked_again() {
    let reader = || {
        For::Caller(ability(|rules| {
            rules.tenant(1).can(Read, (Author, Post));
        }))
    };
    let posts = || {
        let light = expression!("100 / {Post::id}" as i64).gt(1);
        let few = Author::posts.filter(Post::title.eq("T") & light).limit(5);
        Repo::<Post>::scoped(Read).limit(None).of(few, 1)
    };
    let held = unserved(reader(), async { posts().for_update().statement() });
    let read = unserved(reader(), async { posts().statement() });
    let [held, read] = [held.await, read.await].map(|written| {
        let written = unqualified(written.expect("a statement").text());
        let (reached, chosen) = written.split_once(" AS t4 WHERE ").expect("those chosen");
        let shield = r#"AND CASE WHEN t1."deleted_at" IS NULL AND t1."org_id" = $2::int8 THEN EX"#;
        assert!(reached.contains(shield), "{reached}");
        chosen.to_owned()
    });
    let one_of_them = r#"t4."id" = t1."id" AND t2."deleted_at" IS NULL AND t2."org_id" = $8::int8 AND t2."id" = $9::int8"#;
    assert_eq!(read, format!("{one_of_them}) END"));
    let again =
        r#"t1."author_id" = t2."id" AND (t1."title" = $10::text AND (100 / t1."id") > $11::int8)"#;
    let ends = r#") IS TRUE END ORDER BY t1."id" ASC FOR NO KEY UPDATE"#;
    assert_eq!(held, format!("{one_of_them} AND {again}{ends}"));
}

/// Sent, it would say that no server answers.
#[tokio::test]
async fn an_offset_beside_a_lock_is_refused_unsent() {
    let held = || posts().offset(20).for_update();
    for read in [
        unserved(For::Job, held().all()).await.map(drop),
        unserved(For::Job, held().skip_locked().one())
            .await
            .map(drop),
        unserved(For::Job, held().find_by_id(1)).await.map(drop),
    ] {
        let Err(Failed::Repo(met @ RepoError::Other { .. })) = read else {
            panic!("{read:?}");
        };
        let said = "a lock takes no `offset`: the rows it passes over would be locked too";
        assert_eq!(met.to_string(), said);
    }
}
