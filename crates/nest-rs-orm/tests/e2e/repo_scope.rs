//! Covers `src/repo_scope.rs`: every path to a row under two tenants, each filter it holds taken
//! away in turn.

use std::fmt::Write as _;
use std::ops::Range;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Create, Delete, Read, Update};
use nest_rs_database::__private::{BelongsTo, Condition, Entity, Statement, Timestamp, Value};
use nest_rs_orm::__private::{
    Repo, RepoDeleteMany, RepoError, RepoInsert, RepoSelect, RepoUpdateMany, unqualified,
};
use nest_rs_orm_macros::{condition, entity, expression};

use crate::BLOG;
use crate::blog::{Author, Comment, For, NewPost, Post, PostStatus, ability, unit};
use crate::lab::Lab;

/// What the people of an org may do: the posts of an author of theirs who is not banned are
/// theirs to write too.
fn rules(rules: &mut RowRules<'_>, org: i64) {
    let mut org = rules.tenant(org);
    org.can(Read, (Author, Post, Comment));
    org.can((Create, Update, Delete), Post)
        .when(Post::author.has(Author::banned.eq(false)));
}

/// `statement` with each value it binds written in it.
fn told(statement: &Statement) -> String {
    let mut text = unqualified(statement.text());
    for (place, value) in statement.values().iter().enumerate().rev() {
        let value = match value {
            Value::BigInt(number) => number.to_string(),
            Value::Bool(held) => held.to_string(),
            Value::Text(text) => format!("'{text}'"),
            Value::Label(_, label) => format!("'{label}'"),
            Value::Timestamp(at) => format!("'{at}'"),
            Value::Null(_) => "NULL".to_owned(),
            other => panic!("no path binds {other:?}"),
        };
        text = text.replace(&format!("${}::", place + 1), &format!("{value}::"));
    }
    text
}

/// Where `text` holds a row to its tenant, or to being live, or deleted.
fn filters(text: &str) -> Vec<Range<usize>> {
    let ends = [
        r#"."deleted_at" IS NULL"#,
        r#"."deleted_at" IS NOT NULL"#,
        r#"."org_id" = 1::bigint"#,
    ];
    let mut found: Vec<_> = ends
        .iter()
        .flat_map(|end| text.match_indices(end))
        .map(|(at, end)| text[..at].rfind('t').expect("its row's name")..at + end.len())
        .collect();
    found.sort_by_key(|place| place.start);
    found
}

/// One path to a row, for a caller of org 1: what it sends in each of its cases, how many filters
/// that holds, and the rows the first of them answers, where they are said.
struct Path {
    said: &'static str,
    cases: Vec<String>,
    filters: usize,
    answers: &'static [i64],
}

/// Those `sends` answers in a unit of that caller's.
async fn cases(
    lab: &Lab,
    sends: impl FnOnce() -> Result<Vec<Statement>, RepoError> + Send,
) -> Vec<String> {
    let caller = For::Caller(ability(|of| rules(of, 1)));
    let sent = unit(lab.pool(), caller, async { sends() }).await;
    sent.expect("statements").iter().map(told).collect()
}

async fn read<E: Entity>(
    lab: &Lab,
    said: &'static str,
    select: RepoSelect<E>,
    (filters, answers): (usize, &'static [i64]),
) -> Path {
    Path {
        said,
        cases: cases(lab, || Ok(vec![select.statement()?])).await,
        filters,
        answers,
    }
}

/// What `text` answers, each row whole, or that the server refuses it: nothing of it is kept.
async fn answered(lab: &mut Lab, text: &str) -> Vec<Vec<String>> {
    let rows = lab.tried(text).await;
    let mut rows = rows.unwrap_or_else(|refused| vec![vec![refused]]);
    rows.sort_unstable();
    rows
}

/// Each filter `path` holds that none of its cases misses when it is taken away.
async fn unmissed(lab: &mut Lab, path: Path, report: &mut String) {
    let first = &path.cases[0];
    let found = filters(first);
    assert_eq!(found.len(), path.filters, "{}: {first}", path.said);
    if !path.answers.is_empty() {
        let rows = answered(lab, first).await;
        let ids: Vec<i64> = rows
            .iter()
            .map(|row| row[0].parse().expect("an id"))
            .collect();
        assert_eq!(ids, path.answers, "{}: {first}", path.said);
    }
    for (place, filter) in found.into_iter().enumerate() {
        let mut missed = false;
        for case in &path.cases {
            let at = filters(case).swap_remove(place);
            let without = format!("{}true{}", &case[..at.start], &case[at.end..]);
            missed |= answered(lab, &without).await != answered(lab, case).await;
        }
        if !missed {
            let _ = writeln!(report, "{}: `{}` {place}", path.said, &first[filter]);
        }
    }
}

fn unbanned() -> Condition<Post> {
    Post::author.has(Author::banned.eq(false))
}

fn by_others() -> Condition<Post> {
    Post::author.has(Author::id.ne(1) & Author::id.ne(5))
}

fn any_of<const N: usize>(ids: [i64; N]) -> Condition<Post> {
    let ids = ids.map(|id| Post::id.eq(id)).into_iter();
    ids.reduce(|a, b| a | b).expect("a condition")
}

const POSTS: &[i64] = &[100, 110, 120, 130, 140, 150];

#[tokio::test]
async fn every_table_a_read_names_holds_the_filter_of_its_tenant_and_of_its_live_rows() {
    let mut lab = Lab::holding(BLOG).await;
    let (posts, every) = (
        || Repo::<Post>::scoped(Read),
        || Repo::<Post>::unscoped().limit(None),
    );
    let last = posts().order_by(Post::id.desc()).limit(1);
    let comments = Repo::<Comment>::scoped(Read).filter(Comment::post.has(unbanned()));
    let paths = [
        read(&lab, "all", posts(), (2, POSTS)).await,
        read(&lab, "one", last, (2, &[150])).await,
        read(
            &lab,
            "any of",
            posts().filter(any_of([110, 111, 210])),
            (2, &[110]),
        )
        .await,
        read(&lab, "a relation", posts().filter(unbanned()), (4, &[110])).await,
        // An author of another org, or deleted, is no author to its reader.
        read(
            &lab,
            "none related",
            posts().filter(!by_others()),
            (4, POSTS),
        )
        .await,
        read(&lab, "a relation of a relation", comments, (6, &[1100])).await,
        read(
            &lab,
            "with the deleted",
            Repo::<Post>::with_tombstones(Read),
            (1, &[]),
        )
        .await,
        // The relation is the grant's own, held to live rows alone.
        read(
            &lab,
            "to delete",
            Repo::<Post>::scoped(Delete),
            (2, &[110, 111, 130, 131]),
        )
        .await,
        read(&lab, "unscoped", every(), (1, &[])).await,
        read(
            &lab,
            "unscoped, a relation",
            every().filter(!by_others()),
            (2, &[]),
        )
        .await,
    ];
    let mut report = String::new();
    for path in paths {
        unmissed(&mut lab, path, &mut report).await;
    }
    assert!(report.is_empty(), "nothing misses:\n{report}");
}

/// A post of `org` by `author`, inserted by one of org 1.
fn inserted(slug: &str, org: i64, author: i64) -> RepoInsert<Post> {
    let new = NewPost {
        slug: slug.into(),
        title: "New".into(),
    };
    let new = Repo::insert(new).set(Post::status, PostStatus::Draft);
    new.set(Post::org_id, org).set(Post::author_id, author)
}

/// The rows a write finds, in each of its cases; what it leaves of them; and, in an upsert, what
/// it would insert.
#[tokio::test]
async fn every_table_a_write_names_holds_the_filter_of_its_tenant_and_of_its_live_rows() {
    let mut lab = Lab::holding(BLOG).await;
    // 110 is by `ada`, 120 by `bob`, deleted, 130 by `eve`, of org 2, 111 deleted, 210 org 2's.
    let change = |id| Repo::<Post>::update(id).set(Post::title, "New");
    let update = cases(&lab, || {
        let found = [110, 111, 120, 210].map(|id| change(id).statement());
        let left = [
            change(110).set(Post::org_id, 2).statement(),
            change(110).set(Post::author_id, 2).statement(),
        ];
        let sent = found
            .into_iter()
            .chain(left)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(sent.into_iter().flatten().collect())
    });
    let update = update.await;
    let many = cases(&lab, || {
        // 130 would be given to org 2, and 110 to `bob`.
        let moved = |rows: RepoUpdateMany<Post>| {
            let org =
                expression!("CASE WHEN {Post::id} = 130 THEN 2 ELSE {Post::org_id} END" as i64);
            let by = expression!(
                "CASE WHEN {Post::id} = 110 THEN 2 ELSE {Post::author_id} END" as Option<i64>
            );
            let moved = rows.set(Post::org_id, org).set(Post::author_id, by);
            moved.statement()
        };
        let every = || Repo::<Post>::update_many(any_of([110, 111, 120, 130, 210]));
        let first = every().order_by(Post::id.asc()).limit(9);
        let sent = [moved(every())?, moved(first)?];
        Ok(sent.into_iter().flatten().collect())
    });
    let mut many = many.await;
    let bounded = many.pop().expect("two of them");
    let insert = cases(&lab, || {
        [(1, 1), (2, 1), (1, 2)]
            .map(|(org, by)| inserted("new", org, by).statement())
            .into_iter()
            .collect()
    });
    let insert = insert.await;
    let upsert = cases(&lab, || {
        let met = |slug, org, by| inserted(slug, org, by).or_update(Post::slug);
        let told = [("new", 1, 1), ("new", 2, 1), ("new", 1, 2), ("p110", 1, 1)];
        let told = told.map(|(slug, org, by)| met(slug, org, by).statement());
        // The post of another org's, of a deleted author's, and given away.
        let own = || met("p110", 1, 1).set(Post::title, "New");
        let others = ["p210", "p120"].map(|slug| met(slug, 1, 1).statement());
        let given = [
            own().set(Post::org_id, 2).statement(),
            own().set(Post::author_id, 2).statement(),
        ];
        let deleted = met("p111", 1, 1).statement();
        let sent = told.into_iter().chain(others).chain(given);
        sent.chain([deleted]).collect()
    });
    let mut upsert = upsert.await;
    // 111 is met where an index of every row stands beside the one of the live ones.
    let deleted = upsert.pop().expect("the last of them");
    upsert.push(format!("CREATE UNIQUE INDEX ON post (slug); {deleted}"));
    let path = |said, cases, filters| Path {
        said,
        cases,
        filters,
        answers: &[],
    };
    let paths = [
        // What it finds: three filters. What it leaves: two.
        path("update", update, 5),
        path("update many", many, 5),
        path("update the first", vec![bounded], 5),
        path("insert", insert, 2),
        // Its key's index, what it finds, what it inserts, what it leaves.
        path("upsert", upsert, 8),
    ];
    let mut report = String::new();
    for path in paths {
        unmissed(&mut lab, path, &mut report).await;
    }
    assert!(report.is_empty(), "nothing misses:\n{report}");
}

/// The rows a delete finds, and those what undoes one does.
#[tokio::test]
async fn every_table_a_delete_names_holds_the_filter_of_its_tenant_and_of_its_live_rows() {
    let mut lab = Lab::holding(BLOG).await;
    type Way = fn(Condition<Post>) -> RepoDeleteMany<Post>;
    let ways: [(_, Way, _, &'static [i64]); 3] = [
        // One deleted already is erased too.
        ("delete", Repo::<Post>::delete_many, 2, &[110, 111]),
        ("soft delete", Repo::<Post>::soft_delete_many, 3, &[110]),
        ("restore", Repo::<Post>::restore_many, 3, &[111]),
    ];
    let mut report = String::new();
    for (said, way, filters, answers) in ways {
        let sent = cases(&lab, || {
            let every = || way(any_of([110, 111, 120, 121, 210, 211]));
            let first = every().order_by(Post::id.asc()).limit(9);
            Ok(vec![every().statement()?, first.statement()?])
        });
        for text in sent.await {
            let found = text.split(" RETURNING ").next().expect("a statement");
            let cases = vec![format!(r#"{found} RETURNING t1."id""#)];
            let path = Path {
                said,
                cases,
                filters,
                answers,
            };
            unmissed(&mut lab, path, &mut report).await;
        }
    }
    assert!(report.is_empty(), "nothing misses:\n{report}");
}

/// The posts of org 1's authors, whom the server joins to them: it asks first what a caller does of
/// each post.
fn of_its_authors(rules: &mut RowRules<'_>) {
    rules.can(Read, (Author, Comment));
    let own = Post::author.has(Author::org_id.eq(1));
    rules.can((Read, Update, Delete), Post).when(own);
}

/// What fails on the posts 130 and 131, by `eve`, of org 2.
fn failing() -> Condition<Post> {
    condition!("1 / (({Post::id} - 130) * ({Post::id} - 131)) = 0")
}

#[tokio::test]
async fn a_row_its_caller_may_not_reach_fails_nothing_they_ask() {
    let lab = Lab::holding(BLOG).await;
    let own = || For::Caller(ability(of_its_authors));
    let read = unit(lab.pool(), own(), async {
        let posts = Repo::<Post>::scoped(Read).filter(failing()).all().await?;
        let comments = Repo::<Comment>::scoped(Read).filter(Comment::post.has(failing()));
        Ok((posts.len(), comments.all().await?.len()))
    });
    assert_eq!(read.await.expect("answers"), (4, 8));
    let write = unit(lab.pool(), own(), async {
        let changed = Repo::<Post>::update_many(failing()).set(Post::title, "Own");
        let first = Repo::<Post>::update_many(failing()).set(Post::title, "Own");
        Ok([
            changed.await?,
            first.order_by(Post::id.asc()).limit(1).await?,
            Repo::<Post>::soft_delete_many(failing()).await?,
            Repo::<Post>::restore_many(failing()).await?,
            Repo::<Post>::delete_many(failing()).await?,
        ])
    });
    assert_eq!(write.await.expect("writes"), [4, 1, 4, 8, 8]);
}

/// Another reading of `post`, with what the server computes as it reads a row.
#[expect(dead_code, reason = "a few of its fields are asked of")]
#[entity(table = "post")]
struct Weighed {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    author_id: Option<i64>,
    author: BelongsTo<Author>,
    title: String,
    #[column(generated)]
    weight: i64,
    deleted_at: Option<Timestamp>,
}

#[tokio::test]
async fn a_generated_column_that_fails_on_a_row_its_caller_may_not_reach_fails_nothing() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "ALTER TABLE post ADD weight bigint
             GENERATED ALWAYS AS (1 / ((id - 130) * (id - 131))) VIRTUAL",
    )
    .await;
    let own = For::Caller(ability(|rules| {
        rules.can(Read, Author);
        let own = Weighed::author.has(Author::org_id.eq(1));
        rules.can((Read, Update), Weighed).when(own);
    }));
    let asked = unit(lab.pool(), own, async {
        let light = || Weighed::weight.eq(0);
        let posts = Repo::<Weighed>::scoped(Read).filter(light()).all().await?;
        let changed = Repo::<Weighed>::update_many(light()).set(Weighed::title, "Own");
        Ok((posts.len(), changed.limit(1).await?))
    });
    assert_eq!(asked.await.expect("answers"), (4, 1));
}

/// The server puts the rows of a table in an order before it joins them, where it finds that cheap.
#[tokio::test]
async fn a_row_its_caller_may_not_reach_fails_no_order_they_ask() {
    let mut lab = Lab::holding(BLOG).await;
    let name: Vec<(String,)> = lab.rows("SELECT current_database()::text").await;
    for cheap in [
        "parallel_setup_cost = 0",
        "parallel_tuple_cost = 0",
        "min_parallel_table_scan_size = 0",
    ] {
        let database = &name[0].0;
        lab.execute(&format!("ALTER DATABASE \"{database}\" SET {cheap}"))
            .await;
    }
    lab.execute("ANALYZE").await;
    let own = For::Caller(ability(of_its_authors));
    let first = unit(lab.pool(), own, async {
        let by = expression!("1 / ({Post::id} - 130)" as i64);
        Repo::<Post>::scoped(Read).order_by(by.asc()).one().await
    });
    assert_eq!(first.await.expect("rows").map(|post| post.id), Some(110));
}

/// A comparison of a column finds its rows by the column's index, and what can fail beside it, or
/// alone, by the tenant's.
#[tokio::test]
async fn what_a_caller_asks_leaves_a_statement_its_indexes() {
    let mut lab = Lab::holding(BLOG).await;
    let posts = Repo::<Post>::scoped;
    let read = cases(&lab, || {
        let by_slug = posts(Read).filter(Post::slug.eq("p110") & failing());
        Ok(vec![
            posts(Read).filter(failing()).statement()?,
            by_slug.statement()?,
        ])
    });
    let read = read.await;
    lab.execute("SET enable_seqscan = off").await;
    for (index, column, text) in [
        ("the_tenants", "org_id", &read[0]),
        ("the_columns", "slug", &read[1]),
    ] {
        lab.execute(&format!("CREATE INDEX {index} ON post ({column})"))
            .await;
        let plan = lab.tried(&format!("EXPLAIN {text}")).await.expect("a plan");
        assert!(plan.concat().concat().contains(index), "{plan:#?}");
    }
}
