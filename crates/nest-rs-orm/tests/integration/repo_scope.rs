//! Covers `src/repo_scope.rs`: what holds a statement to its caller's rows, read off the unit it
//! runs in, and what is said where nothing does.

use nest_rs_authz::__private::{AmbientAbility, RowRules};
use nest_rs_authz::{Ability, AbilityBuilder, Delete, Manage, Read, Update};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{BelongsTo, Condition, Expression, HasMany, Value};
use nest_rs_orm::__private::{Repo, RepoError, RepoSelect, unqualified};
use nest_rs_orm_macros::entity;
use nest_rs_testing::LogCapture;

use crate::blog::{Author, Failed, For, Post, PostStatus, ability, forbidden};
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
    let org = r#"t1."org_id" = $1::int8"#;
    let own = format!(r#"({org} AND t1."author_id" = $2::int8)"#);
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
            r#"{LIVE} AND (t1."org_id" = $1::int8 AND NOT ({own} AND t2."banned" = $2::bool))) AND {asked_for} AND t3."org_id" = $3::int8 AND t3."name" = $4::text)"#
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
            r#"CASE WHEN {LIVE} AND t1."org_id" = ${org}::int8 THEN {asked} > {bound}::int8 END"#
        )
    };
    let shielded = shield(2, r#"(t1."id" + ($3::int8))"#, "$4");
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
                shield(3, r#"(t1."id" + ($4::int8))"#, "$5")
            ),
        ),
        (
            posts()
                .filter(Post::slug.like("a%"))
                .filter(Post::author_id.is_in([1, 2])),
            r#"t1."slug" ~~ $2::text AND t1."author_id" = ANY($3::int8[])"#.to_owned(),
        ),
        (
            posts().filter(Post::author.has((Author::id + 1).gt(2))),
            format!(
                r#"CASE WHEN {LIVE} AND t1."org_id" = $2::int8 THEN EXISTS (SELECT 1 FROM "author" AS t2 WHERE t2."id" = t1."author_id" AND t2."deleted_at" IS NULL AND t2."org_id" = $3::int8 AND {}) END"#,
                shield(4, r#"(t2."id" + ($5::int8))"#, "$6").replace("t1.", "t2.")
            ),
        ),
    ] {
        let expected = format!(r#"{LIVE} AND t1."org_id" = $1::int8 AND {expected}"#);
        assert_eq!(text(asked(caller(), select).await), expected);
    }
    let ordered = posts().order_by((Post::id + 1).desc());
    let ordered = text(asked(caller(), ordered).await);
    let (_, order) = ordered.split_once(" ORDER BY ").expect("an order");
    let by = r#"CASE WHEN t1."deleted_at" IS NULL AND t1."org_id" = $2::int8 THEN (t1."id" + ($3::int8)) END DESC, t1."id" DESC"#;
    assert_eq!(order, by);
}

/// A deleted row is out of the reach of one who reads every row too.
#[tokio::test]
async fn what_a_row_can_fail_is_asked_of_the_live_ones_whoever_asks() {
    let every = || For::Caller(ability(|rules| rules.can(Read, (Post, Author, Line))));
    let sum = || (Post::id + 1).gt(2);
    let shield =
        |row: &str, asks: &str| format!(r#"CASE WHEN {row}."deleted_at" IS NULL THEN {asks} END"#);
    let of_posts = format!(
        "{LIVE} AND {}",
        shield("t1", r#"(t1."id" + ($1::int8)) > $2::int8"#)
    );
    for (of, posts) in [
        (every(), Repo::<Post>::scoped(Read)),
        (For::Job, Repo::<Post>::unscoped().limit(20)),
    ] {
        // A row is found live before it is put in an order.
        let select = posts.filter(sum()).order_by((Post::id + 1).desc());
        let asked = text(asked(of, select).await);
        let (filter, order) = asked.split_once(" ORDER BY ").expect("an order");
        assert_eq!(filter, of_posts);
        assert!(
            order.starts_with(r#"(t1."id" + ($3::int8)) DESC"#),
            "{order}"
        );
    }
    let related = Repo::<Post>::unscoped().filter(Post::author.has((Author::id + 1).gt(2)));
    let related = text(asked(For::Job, related).await);
    let of_authors = shield("t2", r#"(t2."id" + ($1::int8)) > $2::int8"#);
    assert!(related.contains(&of_authors), "{related}");
    // One no soft delete keeps hides none.
    let lines = unserved(every(), async {
        Repo::<Line>::scoped(Read)
            .filter(Line::each.gt(1))
            .statement()
    });
    let lines = unqualified(lines.await.expect("a statement").text());
    assert!(lines.contains(r#" WHERE t1."each" > $1::int8"#), "{lines}");
}

/// The server computes a virtual column as it reads it, and finds a stored one by its index, which a
/// `CASE` would hide.
#[tokio::test]
async fn a_virtual_column_can_fail_and_a_stored_one_cannot() {
    let asked = unserved(caller_of_lines(), async {
        let lines = || Repo::<Line>::scoped(Read);
        let by = lines().filter(Line::each.gt(1)).order_by(Line::each.asc());
        let key = lines().filter(Line::id.eq(1)).order_by(Line::id.asc());
        let total = Line::total.is_in(lines().select(Line::total));
        let total = lines().filter(total).order_by(Line::total.asc());
        let both = lines().union_all(lines()).order_by(Line::each.asc());
        let both = both.limit(5).statement()?;
        Ok([by.statement()?, key.statement()?, total.statement()?, both])
    });
    let [by, key, total, both] = asked.await.expect("statements");
    let shield = |org: u8, asked: &str| {
        format!(r#"CASE WHEN t1."org_id" = ${org}::int8 THEN t1."each"{asked} END"#)
    };
    let (filter, order) = (shield(2, " > $3::int8"), shield(4, ""));
    let end = format!(r#" AND {filter} ORDER BY {order} ASC, t1."id" ASC"#);
    let by = unqualified(by.text());
    assert!(by.ends_with(&end), "{by}");
    let key = unqualified(key.text());
    let end = r#" AND t1."id" = $2::int8 ORDER BY t1."id" ASC"#;
    assert!(key.ends_with(end), "{key}");
    let total = unqualified(total.text());
    assert!(
        !total.contains("CASE") && !total.contains("OFFSET"),
        "{total}"
    );
    let end = r#" ORDER BY t1."total" ASC, t1."id" ASC"#;
    assert!(total.ends_with(end), "{total}");
    // Nor is a row put in an order by it before its caller is known to reach it.
    let both = unqualified(both.text());
    assert_eq!(both.matches(" OFFSET 0)").count(), 2, "{both}");
}

/// So can a value of a relation that asks for one, and a condition answered as a value.
#[tokio::test]
async fn what_a_relation_adds_up_fails_where_a_row_of_it_does() {
    let asked = unserved(caller_of_lines(), async {
        let lines = || Repo::<Line>::scoped(Read);
        let of = |value: Expression<Line, Option<i64>>| lines().filter(value.gt(1)).statement();
        Ok([
            of(Line::within.aggregate(Line::each.max()))?,
            of(Line::within
                .filter(Line::each.gt(1))
                .aggregate(Line::id.max()))?,
            of(Line::parent.select(Line::each))?,
            of(Line::within.aggregate(Line::id.max()))?,
            of(Line::parent.select(Line::total))?,
            lines().order_by(Line::each.gt(1).desc()).statement()?,
            lines().order_by(Line::total.gt(1).desc()).statement()?,
            // What integers add up to is cast, which fails past an `i64`.
            of(Line::within.aggregate(Line::id.sum()))?,
            of(Line::parent.select(Line::within.aggregate(Line::total.sum())))?,
            lines()
                .order_by(Line::within.aggregate(!Line::id.sum().gt(1)).desc())
                .statement()?,
        ])
    });
    let shielded = asked.await.expect("statements").map(|asked| {
        let text = unqualified(asked.text());
        text.contains(r#"CASE WHEN t1."org_id" = "#)
    });
    let expected = [
        true, true, true, false, false, true, false, true, true, true,
    ];
    assert_eq!(shielded, expected);
}

#[entity]
struct Line {
    #[column(key, generated)]
    id: i64,
    within_id: Option<i64>,
    #[relation(key = within_id)]
    parent: BelongsTo<Line>,
    #[relation(key = within_id)]
    within: HasMany<Line>,
    #[column(tenant)]
    org_id: i64,
    #[column(generated = virtual)]
    each: i64,
    #[column(generated)]
    total: i64,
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

/// What a select of posts by their slug asks, for a caller whom two policies hold.
async fn by_slug_of_both(one: Ability, other: Ability) -> Result<String, Failed> {
    let select = || Repo::scoped(Read).filter(Post::slug.eq("a"));
    let both = nest_rs_authz::with_ability(other.into(), async { select().statement() });
    let written = unserved(For::Caller(one), both).await?;
    Ok(unqualified(written.text()))
}

/// One grant is enough, whichever policy it is of, and under whichever action it opens a read.
#[tokio::test]
async fn a_column_one_grant_to_read_leaves_out_is_asked_for_by_no_statement() {
    let logs = LogCapture::install();
    let by_slug = || Repo::scoped(Read).filter(Post::slug.eq("a"));
    let half = |wildcard| {
        ability(move |rules| {
            rules.can(Read, Post).when(Post::author_id.eq(1));
            let columns = (Post::title, Post::status);
            match wildcard {
                true => drop(rules.can(Manage, Post).fields(columns)),
                false => drop(rules.can(Read, Post).fields(columns)),
            }
            rules.can(Update, Post);
            rules.cannot(Read, Post).when(Post::author_id.eq(2));
        })
    };
    let whole = || ability(|rules| drop(rules.can(Read, Post)));
    let refused = |answer: Result<String, Failed>| match answer {
        Err(Failed::Repo(refused)) => forbidden::<()>(Err(refused)),
        other => panic!("a refusal: {other:?}"),
    };
    let one =
        |rules, select| async { asked(For::Caller(rules), select).await.map(|asked| asked.0) };
    assert_eq!(refused(one(half(false), by_slug()).await), ["slug"]);
    let line = logs.expect_one(ORM, "access denied — a column the caller's grants withhold");
    for (field, held) in [("entity", "post"), ("columns", "slug"), ("action", "read")] {
        assert_eq!(line.field(field).as_deref(), Some(held));
    }
    assert_eq!(refused(one(half(true), by_slug()).await), ["slug"]);
    assert_eq!(
        refused(one(half(false), Repo::scoped(Update).filter(Post::slug.eq("a"))).await),
        ["slug"]
    );
    assert_eq!(
        refused(by_slug_of_both(half(false), whole()).await),
        ["slug"]
    );
    assert_eq!(
        refused(by_slug_of_both(whole(), half(false)).await),
        ["slug"]
    );
    // A row is named by its key, whatever a grant gives of it.
    let keyed = Repo::scoped(Read).filter(Post::id.eq(1) & Post::title.eq("a"));
    assert!(one(half(false), keyed).await.is_ok());
    // No row is read where a policy opens none, so none tells anything.
    let none = || ability(|rules| drop(rules.can(Update, Post)));
    for held in [
        by_slug_of_both(half(false), none()).await,
        by_slug_of_both(none(), half(false)).await,
    ] {
        assert!(held.expect("a statement").contains("FALSE"));
    }
}

/// A caller who may write the posts of author 3, and read those `read` says.
fn writer(read: fn() -> Condition<Post>) -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(7);
        org.can(Read, Post).when(read());
        org.can((Update, Delete), Post).when(Post::author_id.eq(3));
    }))
}

#[tokio::test]
async fn what_is_asked_under_another_action_is_asked_of_the_rows_its_caller_reads() {
    let own = r#"(t1."org_id" = $1::int8 AND t1."author_id" = $2::int8)"#;
    let titled = || Repo::scoped(Update).filter(Post::title.eq("a"));
    let drafts = || Post::status.eq(PostStatus::Draft);
    // The org both hold it to is asked once.
    let read = own.replace(')', r#" AND t1."status" = $3::text)"#);
    assert_eq!(
        text(asked(writer(drafts), titled()).await),
        format!(r#"{LIVE} AND {read} AND t1."title" = $4::text"#)
    );
    // By its key, and by nothing.
    for (select, by) in [
        (Repo::scoped(Update), ""),
        (
            Repo::scoped(Update).filter(Post::id.eq(1)),
            r#" AND t1."id" = $3::int8"#,
        ),
    ] {
        let plain = text(asked(writer(drafts), select).await);
        assert_eq!(plain, format!("{LIVE} AND {own}{by}"));
    }
    // One who reads the rows they write, and no other.
    let same = text(asked(writer(|| Post::author_id.eq(3)), titled()).await);
    assert_eq!(
        same,
        format!(r#"{LIVE} AND {own} AND t1."title" = $3::text"#)
    );
    // Where they read none of them, nothing is sent: no server listens there.
    let none = unserved(writer(Condition::never), async {
        let titled = || Post::title.eq("a");
        let found = Repo::<Post>::scoped(Update).filter(titled()).all().await?;
        let changed = Repo::<Post>::update_many(titled()).set(Post::title, "b");
        assert_eq!((found.len(), changed.await?), (0, 0));
        Repo::<Post>::update(1).set(Post::title, Post::title).await
    });
    let none = none.await;
    assert!(
        matches!(none, Err(Failed::Repo(RepoError::NotFound))),
        "{none:?}"
    );
}

/// It says so after its columns, for its reply to go by, and nothing more is asked where the row or
/// what its statement asks of it tells.
#[tokio::test]
async fn a_row_says_whether_its_caller_reads_it_where_nothing_else_does() {
    let caller = |read: fn() -> Condition<Post>| {
        For::Caller(ability(|rules| {
            rules.can(Update, Post);
            rules.can(Read, Post).when(read());
        }))
    };
    let by_relation = || Post::author.has(Author::banned.eq(false));
    let managing = For::Caller(ability(|rules| {
        rules.can(Manage, Post).when(by_relation());
    }));
    let to_change = || Repo::<Post>::scoped(Update);
    let said = |row: u8, place: u8| {
        format!(
            r#"(EXISTS (SELECT 1 FROM "author" AS t{row} WHERE t{row}."id" = t1."author_id" AND t{row}."deleted_at" IS NULL AND t{row}."banned" = ${place}::bool)"#
        )
    };
    let told = format!(", {}) IS TRUE", said(2, 1));
    let told = told.as_str();
    for (of, select, expected) in [
        (caller(by_relation), to_change(), told),
        (caller(by_relation), Repo::scoped(Read), ""),
        (managing, Repo::scoped(Manage), ""),
        // It asks of the row more than its key, so of those they read alone.
        (
            caller(by_relation),
            to_change().filter(Post::slug.eq("a")),
            "",
        ),
        (caller(by_relation), Repo::unscoped().limit(None), ""),
        (caller(|| Post::author_id.eq(3)), to_change(), ""),
    ] {
        let written = unserved(of, async { select.statement() }).await;
        let written = unqualified(written.expect("a statement").text());
        let (columns, _) = written
            .split_once(r#" FROM "post" AS t1"#)
            .expect("a table");
        let (_, past) = columns
            .split_once(r#"t1."deleted_at""#)
            .expect("its last column");
        assert_eq!(past, expected, "{written}");
    }
    let update = unserved(caller(by_relation), async {
        Repo::<Post>::update(1).set(Post::title, "New").statement()
    });
    let update = update.await.expect("a statement").expect("a change");
    let update = unqualified(update.text());
    let (_, past) = update
        .rsplit_once(r#"t1."deleted_at""#)
        .expect("its last column");
    // One it waited for is asked again, once it holds it.
    let stood = r#", CASE WHEN old."ctid" IS NULL OR EXISTS (SELECT 1 FROM "post" AS t2 WHERE t2."id" = old."id" AND t2."ctid" = old."ctid") THEN "#;
    let told = format!("{stood}{} IS TRUE) IS TRUE END", said(3, 4));
    assert_eq!(past, told, "{update}");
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
