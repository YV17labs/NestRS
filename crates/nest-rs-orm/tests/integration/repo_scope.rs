//! Covers `src/repo_scope.rs`: what holds a statement to its caller's rows, read off the unit it
//! runs in, and what is said where nothing does.

use nest_rs_authz::__private::{AmbientAbility, RowRules};
use nest_rs_authz::{AbilityBuilder, Delete, Manage, Read, Update};
use nest_rs_database::__private::Value;
use nest_rs_database::__private::target::ORM;
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect, unqualified};
use nest_rs_testing::LogCapture;

use crate::blog::{Author, Failed, For, Post, PostStatus, ability};
use crate::unserved;

/// What the statement of `select` asks of a row, in a unit of `of`'s: nothing where it says no
/// `WHERE`.
async fn asked(of: For, select: RepoSelect<Post>) -> Result<(String, Vec<Value>), Failed> {
    let written = unserved(of, async { select.statement() }).await?;
    let asked = written.text().split_once(" WHERE ");
    let asked = asked.map_or("", |(_, asked)| asked);
    Ok((unqualified(asked), written.values().to_vec()))
}

fn text(asked: Result<(String, Vec<Value>), Failed>) -> String {
    asked.expect("a statement").0
}

const LIVE: &str = r#"t1."deleted_at" IS NULL"#;

#[tokio::test]
async fn a_statement_is_held_to_what_its_action_grants_and_to_the_live_rows() {
    let caller = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(7);
            org.can(Read, Post);
            org.can(Update, Post).when(Post::author_id.eq(3));
            org.can(Delete, Post)
                .when(Post::status.eq(PostStatus::Draft));
        }))
    };
    let org = r#"t1."org_id" = $1::bigint"#;
    let own = format!(r#"({org} AND t1."author_id" = $2::bigint)"#);
    let draft = format!(r#"({org} AND t1."status" = $2::text)"#);
    for (select, expected) in [
        (Repo::scoped(Read), format!("{LIVE} AND {org}")),
        (Repo::scoped(Update), format!("{LIVE} AND {own}")),
        // A delete erases the row a soft delete stamped too.
        (Repo::scoped(Delete), draft),
        (Repo::with_tombstones(Read), org.to_owned()),
        (Repo::unscoped(), LIVE.to_owned()),
        (Repo::with_tombstones_unscoped(), String::new()),
        // Every action at once: a row passes each, and no rule opens a create.
        (Repo::scoped(Manage), format!("{LIVE} AND FALSE")),
    ] {
        assert_eq!(text(asked(caller(), select).await), expected);
    }
}

#[tokio::test]
async fn a_row_a_relation_reaches_is_one_its_caller_reads_and_a_grants_own_is_live_alone() {
    let caller = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(7);
            org.can(Read, Author);
            let banned = Post::author.has(Author::banned.eq(true));
            org.can(Read, Post).when(!banned);
        }))
    };
    let by_ada = || Post::author.has(Author::name.eq("ada"));
    let points = |to: &str| {
        format!(
            r#"EXISTS (SELECT 1 FROM "author" AS {to} WHERE {to}."id" = t1."author_id" AND {to}."deleted_at" IS NULL"#
        )
    };
    let (own, asked_for) = (points("t2"), points("t3"));
    assert_eq!(
        text(asked(caller(), Repo::scoped(Read).filter(by_ada())).await),
        format!(
            r#"{LIVE} AND (t1."org_id" = $1::bigint AND NOT ({own} AND t2."banned" = $2::boolean))) AND {asked_for} AND t3."org_id" = $3::bigint AND t3."name" = $4::text)"#
        )
    );
    assert_eq!(
        text(asked(caller(), Repo::unscoped().filter(by_ada())).await),
        format!(r#"{LIVE} AND {own} AND t2."name" = $1::text)"#),
    );
}

#[tokio::test]
async fn an_entity_no_rule_opens_answers_no_row_and_is_said_once() {
    let logs = LogCapture::install();
    let caller = || For::Caller(ability(|rules| drop(rules.can(Read, Post))));
    let by_ada = || Repo::scoped(Read).filter(Post::author.has(Author::name.eq("ada")));
    for _ in 0..2 {
        let past = text(asked(caller(), by_ada()).await);
        assert!(
            past.contains(r#"t2."deleted_at" IS NULL AND FALSE"#),
            "{past}"
        );
    }
    let said = "no rule of the caller's opens the entity — denying all rows";
    let line = logs.expect_one(ORM, said);
    assert_eq!(line.field("entity").as_deref(), Some("author"));
    assert_eq!(line.field("action").as_deref(), Some("read"));

    // Nothing is sent: no server listens there.
    let read = unserved(caller(), async {
        let none = Repo::<Author>::all().await?;
        assert!(none.is_empty());
        Repo::<Author>::find_by_id(1).await
    });
    assert!(read.await.expect("an answer").is_none());
    logs.expect_one(ORM, said);
}

#[tokio::test]
async fn a_request_nobody_is_known_in_answers_no_row_and_a_job_is_refused() {
    let logs = LogCapture::install();
    let none = unserved(For::Nobody, Repo::<Post>::all()).await;
    assert!(none.expect("an answer").is_empty());
    let line = logs.expect_one(
        ORM,
        "no ambient Ability outside a worker job — denying all rows",
    );
    assert_eq!(line.field("entity").as_deref(), Some("post"));
    assert_eq!(line.field("scope").as_deref(), Some("request"));

    let refused = unserved(For::Job, Repo::<Post>::all()).await;
    let Err(Failed::Repo(refused @ RepoError::Other { .. })) = refused else {
        panic!("a job works for no one: {refused:?}");
    };
    assert!(refused.to_string().contains("`unscoped`"), "{refused}");
    let every = asked(For::Job, Repo::unscoped()).await;
    assert_eq!(text(every), LIVE);
    // One working for a caller reads as they do.
    let narrowed = unserved(For::Job, async {
        let ability = ability(|rules| drop(rules.tenant(7).can(Read, Post)));
        let select = async { Repo::<Post>::scoped(Read).statement() };
        nest_rs_authz::with_ability(ability.into(), select).await
    });
    let narrowed = narrowed.await.expect("a statement");
    assert_eq!(narrowed.values(), [Value::BigInt(7)]);
}

#[tokio::test]
async fn a_visitors_read_that_no_unit_names_answers_no_row_and_says_so() {
    let logs = LogCapture::install();
    let mut visitor = AbilityBuilder::new();
    RowRules::of(&mut visitor).can(Read, Post);
    let visitor = visitor.build_visitor().expect("rules as they are meant");
    let read = unserved(For::Nobody, async {
        let held = AmbientAbility::new(visitor).into();
        nest_rs_core::with_ambient(held, Repo::<Post>::all()).await
    });
    assert!(read.await.expect("an answer").is_empty());
    let line = logs.expect_one(
        ORM,
        "a visitor's read outside the unit naming it — denying all rows",
    );
    assert_eq!(line.level, "warn");
}

#[tokio::test]
async fn out_of_a_unit_nothing_is_read_and_it_is_said() {
    let logs = LogCapture::install();
    let refused = Repo::<Post>::unscoped().all().await;
    let refused = refused.map(drop).expect_err("no unit runs here");
    assert!(refused.to_string().contains("unit of work"), "{refused}");
    assert_eq!(logs.events().len(), 1, "{:#?}", logs.events());
}
