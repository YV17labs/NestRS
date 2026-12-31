//! Covers `src/repo_deletion.rs` and `src/repo_delete_many.rs`: the rows a delete reaches for its
//! caller, how it takes them, and what is refused before anything is sent.

use nest_rs_authz::{Delete, Manage, Read};
use nest_rs_database::__private::target::ORM;
use nest_rs_orm::__private::{Repo, RepoDeleteMany, RepoError, unqualified};
use nest_rs_testing::LogCapture;

use crate::blog::{Comment, Failed, For, Post, Vote, ability};
use crate::unserved;

/// One of org 7, who deletes what is theirs: a delete chooses no column a grant may withhold.
fn seven() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(7);
        org.can((Read, Delete), Comment);
        org.can((Read, Delete), Post).fields(Post::title);
    }))
}

async fn sent<E: nest_rs_database::__private::Entity>(of: For, rows: RepoDeleteMany<E>) -> String {
    let sent = unserved(of, async { rows.statement() }).await;
    unqualified(sent.expect("a statement").text())
}

const LIVE: &str = r#"t1."deleted_at" IS NULL"#;

#[tokio::test]
async fn a_delete_reaches_its_callers_rows_and_a_soft_one_the_live_ones_alone() {
    let (posts, own) = (Post::id.gt(9), r#"t1."org_id" = $"#);
    let erased = sent(seven(), Repo::delete_many(posts.clone())).await;
    assert_eq!(
        erased,
        format!(r#"DELETE FROM "post" AS t1 WHERE {own}1::int8 AND t1."id" > $2::int8"#)
    );
    // It is locked first, so that no row pointing to it is written meanwhile.
    let met = |asked: &str, order: &str| {
        format!(
            r#"WITH nestrs_met (nestrs_k0) AS MATERIALIZED (SELECT t1."id" FROM "post" AS t1 WHERE {asked}{own}1::int8 AND t1."id" > $2::int8{order} FOR UPDATE)"#
        )
    };
    let stamped = sent(seven(), Repo::soft_delete_many(posts.clone())).await;
    let live = met(&format!("{LIVE} AND "), "");
    let set =
        r#"UPDATE "post" AS t1 SET "updated_at" = $3::timestamptz, "deleted_at" = $4::timestamptz"#;
    let by_met = r#"FROM nestrs_met WHERE t1."id" = nestrs_met.nestrs_k0"#;
    assert_eq!(
        stamped,
        format!(r#"{live} {set} {by_met} RETURNING t1."id""#)
    );
    let first = Repo::delete_many(posts.clone()).order_by(Post::id.asc());
    let first = sent(seven(), first.limit(5)).await;
    let ordered = met("", r#" ORDER BY t1."id" ASC LIMIT $3::int8"#);
    assert_eq!(
        first,
        format!(
            r#"{ordered} DELETE FROM "post" AS t1 USING nestrs_met WHERE t1."id" = nestrs_met.nestrs_k0"#
        )
    );
    let back = sent(seven(), Repo::restore_many(posts)).await;
    assert!(
        back.contains(&format!(
            r#"WHERE t1."deleted_at" IS NOT NULL AND {own}3::int8"#
        )),
        "{back}"
    );
    // Whether or not an entity of this binary points to it: another's may.
    let votes = Repo::unscoped().soft_delete_many(Vote::post_id.eq(9));
    assert_eq!(
        sent(For::Job, votes).await,
        format!(
            r#"WITH nestrs_met (nestrs_k0, nestrs_k1) AS MATERIALIZED (SELECT t1."post_id", t1."author_id" FROM "vote" AS t1 WHERE {LIVE} AND t1."post_id" = $1::int8 FOR UPDATE) UPDATE "vote" AS t1 SET "deleted_at" = $2::timestamptz FROM nestrs_met WHERE t1."post_id" = nestrs_met.nestrs_k0 AND t1."author_id" = nestrs_met.nestrs_k1"#
        )
    );
}

#[tokio::test]
async fn a_delete_its_caller_may_not_do_sends_nothing() {
    let none = || For::Caller(ability(|rules| drop(rules.can(Read, Post))));
    let denied = || {
        For::Caller(ability(|rules| {
            rules.can(Manage, Post);
            rules.cannot(Delete, Post);
        }))
    };
    let logs = LogCapture::install();
    // No server is there to have been asked.
    for (past, of) in [none(), denied(), For::Nobody].into_iter().enumerate() {
        let kept = unserved(of, async {
            for none in [
                Repo::<Post>::delete(9).await,
                Repo::<Post>::soft_delete(9).await,
                Repo::<Post>::restore(9).await.map(drop),
            ] {
                assert!(matches!(none, Err(RepoError::NotFound)), "{none:?}");
            }
            let every = || Post::id.gt(0);
            let erased = Repo::<Post>::delete_many(every()).await?;
            let stamped = Repo::<Post>::soft_delete_many(every()).await?;
            Ok((erased, stamped, Repo::<Post>::restore_many(every()).await?))
        });
        assert_eq!(kept.await.expect("a unit that goes on"), (0, 0, 0));
        // Said of each row its caller names, and of no many.
        let said = "access denied — no row of the entity is in the caller's scope";
        assert_eq!(logs.find(ORM, said).len(), 3 * (past + 1));
    }
    let job = unserved(For::Job, Repo::<Post>::soft_delete(9)).await;
    let Err(Failed::Repo(refused)) = job else {
        panic!("a job works for no one: {job:?}");
    };
    assert!(
        refused.to_string().contains("`Repo::<Post>::unscoped()`"),
        "{refused}"
    );
}
