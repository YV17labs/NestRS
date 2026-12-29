//! Covers `src/repo_scope.rs`: what holds a statement to its caller's rows, read off the unit it
//! runs in, and what is said where nothing does.

use nest_rs_authz::__private::{AmbientAbility, RowRules};
use nest_rs_authz::{AbilityBuilder, Delete, Manage, Read, Update};
use nest_rs_database::__private::Value;
use nest_rs_database::__private::target::ORM;
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect, unqualified};
use nest_rs_orm_macros::entity;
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
        (Repo::unscoped().limit(None), LIVE.to_owned()),
        (Repo::unscoped().with_tombstones(), String::new()),
        // Every action at once: a row passes each, and no rule opens a create.
        (Repo::scoped(Manage), format!("{LIVE} AND FALSE")),
    ] {
        assert_eq!(text(asked(caller(), select).await), expected);
    }
}

#[tokio::test]
async fn a_row_a_relation_reaches_is_one_its_caller_reads_and_a_rules_own_is_whosever() {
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
        format!(r#"EXISTS (SELECT 1 FROM "author" AS {to} WHERE {to}."id" = t1."author_id""#)
    };
    let live = |to: &str| format!(r#"{} AND {to}."deleted_at" IS NULL"#, points(to));
    // The rule's bars, so it finds the author a soft delete stamped too.
    let (own, asked_for) = (points("t2"), live("t3"));
    assert_eq!(
        text(asked(caller(), Repo::scoped(Read).filter(by_ada())).await),
        format!(
            r#"{LIVE} AND (t1."org_id" = $1::bigint AND NOT ({own} AND t2."banned" = $2::boolean))) AND {asked_for} AND t3."org_id" = $3::bigint AND t3."name" = $4::text)"#
        )
    );
    assert_eq!(
        text(asked(caller(), Repo::unscoped().filter(by_ada())).await),
        format!(r#"{LIVE} AND {} AND t2."name" = $1::text)"#, live("t2")),
    );
}

/// The server asks what it likes first: an error of a row its caller may not read would tell of it.
#[tokio::test]
async fn what_a_row_can_fail_is_asked_of_those_its_caller_reads_alone() {
    let caller = || {
        For::Caller(ability(|rules| {
            let mut org = rules.tenant(7);
            org.can(Read, (Post, Author));
        }))
    };
    let posts = || Repo::<Post>::scoped(Read);
    let sum = || (Post::id + 1).gt(2);
    let shield = |org: u8, asked: &str, bound: &str| {
        format!(
            r#"CASE WHEN {LIVE} AND t1."org_id" = ${org}::bigint THEN {asked} > {bound}::bigint END"#
        )
    };
    let shielded = shield(2, r#"(t1."id" + ($3::bigint))"#, "$4");
    for (select, expected) in [
        (posts().filter(sum()), shielded.clone()),
        (posts().filter(!sum()), {
            let negated = shielded.replace("THEN ", "THEN NOT (");
            negated.replace(" END", ") END")
        }),
        // What cannot fail beside it stays bare, for an index of its own to find the rows.
        (
            posts().filter(sum() & Post::slug.eq("a")),
            format!(
                r#"t1."slug" = $2::text AND {}"#,
                shield(3, r#"(t1."id" + ($4::bigint))"#, "$5")
            ),
        ),
        (
            posts()
                .filter(Post::slug.like("a%"))
                .filter(Post::author_id.is_in([1, 2])),
            r#"t1."slug" ~~ $2::text AND t1."author_id" = ANY($3::bigint[])"#.to_owned(),
        ),
        (
            posts().filter(Post::author.has((Author::id + 1).gt(2))),
            format!(
                r#"CASE WHEN {LIVE} AND t1."org_id" = $2::bigint THEN EXISTS (SELECT 1 FROM "author" AS t2 WHERE t2."id" = t1."author_id" AND t2."deleted_at" IS NULL AND t2."org_id" = $3::bigint AND {}) END"#,
                shield(4, r#"(t2."id" + ($5::bigint))"#, "$6").replace("t1.", "t2.")
            ),
        ),
    ] {
        let expected = format!(r#"{LIVE} AND t1."org_id" = $1::bigint AND {expected}"#);
        assert_eq!(text(asked(caller(), select).await), expected);
    }
    let ordered = posts().order_by((Post::id + 1).desc());
    let ordered = text(asked(caller(), ordered).await);
    let (_, order) = ordered.split_once(" ORDER BY ").expect("an order");
    let by = r#"CASE WHEN t1."deleted_at" IS NULL AND t1."org_id" = $2::bigint THEN (t1."id" + ($3::bigint)) END DESC, t1."id" DESC"#;
    assert_eq!(order, by);
    // One who reads every row learns nothing of them by an error.
    let every = text(asked(For::Job, Repo::unscoped().filter(sum())).await);
    let bare = format!(r#"{LIVE} AND (t1."id" + ($1::bigint)) > $2::bigint"#);
    assert_eq!(every, bare);
}

/// The server computes a generated column as it reads it, unless its table stores it, which it does
/// of a key.
#[tokio::test]
async fn a_generated_column_can_fail_and_a_generated_key_cannot() {
    let asked = unserved(caller_of_lines(), async {
        let lines = || Repo::<Line>::scoped(Read);
        let by = lines().filter(Line::each.gt(1)).order_by(Line::each.asc());
        let key = lines().filter(Line::id.eq(1)).order_by(Line::id.asc());
        Ok([by.statement()?, key.statement()?])
    });
    let [by, key] = asked.await.expect("statements");
    let shield = |org: u8, asked: &str| {
        format!(r#"CASE WHEN t1."org_id" = ${org}::bigint THEN t1."each"{asked} END"#)
    };
    let (filter, order) = (shield(2, " > $3::bigint"), shield(4, ""));
    let end = format!(r#" AND {filter} ORDER BY {order} ASC, t1."id" ASC"#);
    let by = unqualified(by.text());
    assert!(by.ends_with(&end), "{by}");
    let key = unqualified(key.text());
    let end = r#" AND t1."id" = $2::bigint ORDER BY t1."id" ASC"#;
    assert!(key.ends_with(end), "{key}");
}

#[expect(dead_code, reason = "its statement is read, never a row")]
#[entity]
struct Line {
    #[column(key, generated)]
    id: i64,
    #[column(tenant)]
    org_id: i64,
    #[column(generated)]
    each: i64,
}

fn caller_of_lines() -> For {
    For::Caller(ability(|rules| drop(rules.tenant(7).can(Read, Line))))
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
    assert!(
        refused.to_string().contains("`Repo::<Post>::unscoped()`"),
        "{refused}"
    );
    let every = asked(For::Job, Repo::unscoped().limit(None)).await;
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
