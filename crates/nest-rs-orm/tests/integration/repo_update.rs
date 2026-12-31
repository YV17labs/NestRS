//! Covers `src/repo_update.rs` and `src/repo_update_many.rs`: the rows an update reaches for its
//! caller, what it asks of those it leaves, and what is refused before anything is sent.

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Manage, Update};
use nest_rs_database::__private::Statement;
use nest_rs_database::__private::target::ORM;
use nest_rs_orm::__private::{Repo, RepoError, RepoUpdate, RepoUpdateMany, Set, unqualified};
use nest_rs_testing::LogCapture;

use crate::blog::{Author, Failed, For, Post, PostStatus, ability};
use crate::unserved;

/// One of org 7, `rules` being those of its people.
fn of_seven(rules: impl FnOnce(&mut RowRules<'_>)) -> For {
    For::Caller(ability(rules))
}

async fn one(of: For, update: RepoUpdate<Post, Set>) -> Result<Option<Statement>, Failed> {
    unserved(of, async { update.statement() }).await
}

async fn many(of: For, update: RepoUpdateMany<Post, Set>) -> String {
    let sent = unserved(of, async { update.statement() }).await;
    let sent = sent.expect("a statement").expect("its rows");
    unqualified(sent.text())
}

/// What `statement` asks of the rows it finds, then of those it leaves.
fn asked(statement: Option<Statement>) -> (String, String) {
    let statement = statement.expect("its rows");
    let text = unqualified(statement.text());
    let (_, past) = text.split_once(" WHERE ").expect("a filter");
    let (found, left) = past.split_once(" RETURNING ").expect("an answer");
    let columns = r#""status", t1."created_at", t1."updated_at", t1."deleted_at""#;
    let (_, left) = left.split_once(columns).expect("its columns");
    (found.to_owned(), left.to_owned())
}

const LIVE: &str = r#"t1."deleted_at" IS NULL"#;

#[tokio::test]
async fn an_update_reaches_its_callers_rows_and_asks_the_same_of_those_it_leaves() {
    let title = || Repo::<Post>::update(9).set(Post::title, "B");
    let author = of_seven(|rules| {
        let unbanned = Post::author.has(Author::banned.eq(false));
        rules.tenant(7).can(Update, Post).when(unbanned);
    });
    let related = |row: &str, at: u8| {
        format!(
            r#"(t1."org_id" = ${at}::int8 AND EXISTS (SELECT 1 FROM "author" AS {row} WHERE {row}."id" = t1."author_id" AND {row}."deleted_at" IS NULL AND {row}."banned" = ${}::bool) IS TRUE)"#,
            at + 1
        )
    };
    let sent = one(author, title()).await.expect("a statement");
    let (found, left) = (related("t2", 3), related("t3", 6));
    assert_eq!(
        asked(sent),
        (
            format!(r#"{LIVE} AND {found} AND t1."id" = $5::int8"#),
            format!(", ({left}) IS TRUE"),
        )
    );
    // One no rule narrows is asked nothing more, and so is nobody's.
    for (of, update) in [
        (of_seven(|rules| drop(rules.can(Manage, Post))), title()),
        (
            For::Job,
            Repo::<Post>::unscoped().update(9).set(Post::title, "B"),
        ),
    ] {
        let sent = one(of, update).await.expect("a statement");
        let found = format!(r#"{LIVE} AND t1."id" = $3::int8"#);
        assert_eq!(asked(sent), (found, String::new()));
    }
}

#[tokio::test]
async fn what_a_rule_says_from_is_asked_of_the_row_before_alone() {
    let rules = of_seven(|rules| {
        rules
            .can(Update, Post)
            .from(Post::status.eq(PostStatus::Draft));
        // No draft of author 5's is written, nor given to them.
        rules
            .cannot(Update, Post)
            .when(Post::author_id.eq(5))
            .from(Post::status.eq(PostStatus::Draft));
        rules.cannot(Update, Post).when(Post::id.eq(2));
    });
    let sent = one(rules, Repo::update(9).set(Post::title, "B")).await;
    let (found, left) = asked(sent.expect("a statement"));
    assert_eq!(
        found,
        format!(
            r#"{LIVE} AND (t1."status" = $3::text AND NOT (((t1."author_id" = $4::int8 AND t1."status" = $5::text) OR t1."id" = $6::int8))) AND t1."id" = $7::int8"#
        )
    );
    assert_eq!(
        left,
        r#", ((old."status" = $8::text AND NOT (((t1."author_id" = $9::int8 AND old."status" = $10::text) OR t1."id" = $11::int8)))) IS TRUE"#
    );
}

#[tokio::test]
async fn a_row_meets_for_each_column_set_a_grant_that_permits_it() {
    let rules = || {
        of_seven(|rules| {
            let own = rules.can(Update, Post).when(Post::author_id.eq(3));
            drop(own.fields((Post::title, Post::slug, Post::author_id)));
            let draft = rules.can(Update, Post);
            let draft = draft.when(Post::status.eq(PostStatus::Draft));
            drop(draft.fields((Post::title, Post::status)));
        })
    };
    let (own, draft) = (r#"t1."author_id" = $"#, r#"t1."status" = $"#);
    let post = || Repo::<Post>::update(9);
    let either = [own, draft];
    for (update, met) in [
        (post().set(Post::title, "B"), vec![&either[..]]),
        (post().set(Post::slug, "b"), vec![&[own]]),
        // Two that one grant permits ask it once.
        (
            post().set(Post::slug, "b").set(Post::author_id, 3),
            vec![&[own]],
        ),
        (
            post().set(Post::title, "B").set(Post::slug, "b"),
            vec![&either, &[own]],
        ),
        (
            post()
                .set(Post::slug, "b")
                .set(Post::status, PostStatus::Draft),
            vec![&[own], &[draft]],
        ),
        // Nothing set: whichever reaches it.
        (
            post().set_if_some(Post::title, None::<String>),
            vec![&either],
        ),
    ] {
        let sent = one(rules(), update).await.expect("a statement");
        let sent = sent.expect("its rows");
        let text = unqualified(sent.text());
        let (_, past) = text.split_once(LIVE).expect("the live rows");
        let (found, _) = past.split_once(r#" AND t1."id" ="#).expect("the key");
        let told: Vec<String> = met.iter().map(|any| any.join("|")).collect();
        let mut asked = found.replace(" OR ", "|");
        for said in ["::int8", "::text", "(", ")"] {
            asked = asked.replace(said, "");
        }
        let asked = asked.split(" AND ").skip(1).map(|any| {
            let any = any
                .split('|')
                .map(|one| one.trim_end_matches(char::is_numeric));
            any.collect::<Vec<_>>().join("|")
        });
        assert_eq!(asked.collect::<Vec<_>>(), told, "{found}");
    }
}

#[tokio::test]
async fn an_update_its_caller_may_not_do_sends_nothing_and_only_a_refusal_ends_its_unit() {
    let titled = || of_seven(|rules| drop(rules.can(Update, Post).fields(Post::title)));
    let none = || of_seven(|_| {});
    let denied = || {
        of_seven(|rules| {
            rules.can(Update, Post);
            rules.cannot(Update, Post);
        })
    };
    let logs = LogCapture::install();
    // No server is there to have been asked.
    for (told, of) in [none(), denied(), For::Nobody].into_iter().enumerate() {
        let kept = unserved(of, async {
            let refused = Repo::<Post>::update(9).set(Post::slug, "b").await;
            assert!(matches!(refused, Err(RepoError::NotFound)), "{refused:?}");
            let said = "access denied — no row of the entity is in the caller's scope";
            let said = logs.find(ORM, said);
            assert_eq!(said.len(), told + 1);
            assert_eq!(said[told].field("action").as_deref(), Some("update"));
            Repo::<Post>::update_many(Post::id.gt(0))
                .set(Post::slug, "b")
                .await
        });
        assert_eq!(kept.await.expect("a unit that goes on"), 0);
    }
    for whole in [false, true] {
        let kept = unserved(titled(), async {
            let slug = Repo::<Post>::update(9).set(Post::slug, "b");
            let every = Repo::<Post>::update_many(Post::id.gt(0));
            let refused = match whole {
                true => every.set(Post::slug, "b").await.map(drop),
                false => slug.set(Post::title, "B").await.map(drop),
            };
            let refused = refused.expect_err("no grant permits it");
            assert_eq!(refused.to_string(), "the caller's grants do not cover slug");
            Ok(())
        });
        let kept = kept.await;
        assert!(matches!(kept, Err(Failed::Unit(_))), "{kept:?}");
    }
    let job = unserved(For::Job, async {
        Repo::<Post>::update(9).set(Post::slug, "b").await
    });
    let refused = job.await.map(drop).expect_err("a job works for no one");
    let Failed::Repo(refused) = refused else {
        panic!("its own refusal: {refused:?}");
    };
    assert!(
        refused.to_string().contains("`Repo::<Post>::unscoped()`"),
        "{refused}"
    );
}

#[tokio::test]
async fn many_rows_are_changed_by_one_statement_that_counts_those_it_may_not_leave() {
    let own = || of_seven(|rules| drop(rules.tenant(7).can(Update, Post)));
    let every = || Repo::<Post>::update_many(Post::id.gt(9)).set(Post::title, "B");
    let first = every().order_by(Post::id.desc()).limit(3);
    let set = r#"UPDATE "post" AS t1 SET "title" = $"#;
    let sent = many(own(), every()).await;
    assert_eq!(
        sent,
        format!(
            r#"WITH nestrs_left (nestrs_kept) AS ({set}1::text, "updated_at" = $2::timestamptz WHERE {LIVE} AND t1."org_id" = $3::int8 AND t1."id" > $4::int8 RETURNING (t1."org_id" = $5::int8) IS TRUE) SELECT count(*), count(*) FILTER (WHERE NOT nestrs_kept) FROM nestrs_left"#
        )
    );
    let sent = many(own(), first).await;
    assert_eq!(
        sent,
        format!(
            r#"WITH nestrs_met (nestrs_k0) AS MATERIALIZED (SELECT t1."id" FROM "post" AS t1 WHERE {LIVE} AND t1."org_id" = $1::int8 AND t1."id" > $2::int8 ORDER BY t1."id" DESC LIMIT $3::int8 FOR NO KEY UPDATE), nestrs_left (nestrs_kept) AS ({set}4::text, "updated_at" = $5::timestamptz FROM nestrs_met WHERE t1."id" = nestrs_met.nestrs_k0 RETURNING (t1."org_id" = $6::int8) IS TRUE) SELECT count(*), count(*) FILTER (WHERE NOT nestrs_kept) FROM nestrs_left"#
        )
    );
    let every = || {
        Repo::<Post>::unscoped()
            .update_many(Post::id.gt(9))
            .set(Post::title, "B")
    };
    let sent = many(For::Job, every()).await;
    let plain = format!(r#", "updated_at" = $2::timestamptz WHERE {LIVE} AND t1."id" > $3::int8"#);
    assert_eq!(sent, format!("{set}1::text{plain}"));
    let sent = many(For::Job, every().limit(3)).await;
    assert_eq!(
        sent,
        format!(
            r#"WITH nestrs_met (nestrs_k0) AS MATERIALIZED (SELECT t1."id" FROM "post" AS t1 WHERE {LIVE} AND t1."id" > $1::int8 LIMIT $2::int8 FOR NO KEY UPDATE) {set}3::text, "updated_at" = $4::timestamptz FROM nestrs_met WHERE t1."id" = nestrs_met.nestrs_k0"#
        )
    );
}
