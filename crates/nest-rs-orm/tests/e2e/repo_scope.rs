//! Covers `src/repo_scope.rs`: every path to a row under two tenants, each filter it holds taken
//! away in turn.

use std::fmt::Write as _;
use std::ops::Range;
use std::pin::Pin;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Ability, Create, Delete, Manage, Read, Update, with_ability};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    BelongsTo, BelongsToMany, Condition, DatabaseConfig, DatabasePool, Entity, Expression,
    Loadable, NewRow, Relation, RelationKind, SoftDeletable, Statement, Timestamp, Value,
};
use nest_rs_orm::__private::{
    Insertion, Repo, RepoDeleteMany, RepoError, RepoGroupBy, RepoInsert, RepoSelect,
    RepoUpdateMany, Upsertion, unqualified,
};
use nest_rs_orm_macros::{condition, entity, expression};
use nest_rs_testing::LogCapture;

use crate::BLOG;
use crate::blog::{
    Author, Comment, Failed, For, NewPost, Post, PostStatus, PostTag, TAGS, Tag, Vote, ability,
    forbidden, unit, unknown,
};
use crate::lab::Lab;
use crate::repo_aggregate::{PLANS, set};

/// What the people of an org may do: the posts of an author of theirs who is not banned are
/// theirs to write too.
fn rules(rules: &mut RowRules<'_>, org: i64) {
    let mut org = rules.tenant(org);
    org.can(Read, (Author, Post, Comment, Tag, PostTag));
    org.can((Create, Update, Delete), Post)
        .when(Post::author.has(Author::banned.eq(false)));
}

/// `statement` with each value it binds written in it.
fn told(statement: &Statement) -> String {
    let mut text = unqualified(statement.text());
    for (place, value) in statement.values().iter().enumerate().rev() {
        let value = match value {
            Value::BigInt(number) => number.to_string(),
            Value::Int(number) => number.to_string(),
            Value::Bool(held) => held.to_string(),
            Value::Text(text) => format!("'{text}'"),
            Value::Label(_, label) => format!("'{label}'"),
            Value::Timestamp(at) => format!("'{at}'"),
            Value::Null(_) => "NULL".to_owned(),
            Value::List(_, keys) => {
                let keys = keys.iter().map(|key| match key {
                    Value::BigInt(key) => key.to_string(),
                    Value::Text(text) => text.clone(),
                    Value::Label(_, label) => (*label).to_owned(),
                    Value::Timestamp(at) => at.to_string(),
                    other => panic!("no path is reached from {other:?}"),
                });
                format!("'{{{}}}'", keys.collect::<Vec<_>>().join(","))
            }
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
        r#"."org_id" = 1::int8"#,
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

async fn read<E: Entity, R: Send + 'static>(
    lab: &Lab,
    said: &'static str,
    select: RepoSelect<E, R>,
    found: (usize, &'static [i64]),
) -> Path {
    stated(lab, said, || select.statement(), found).await
}

/// What `statement` answers.
async fn stated(
    lab: &Lab,
    said: &'static str,
    statement: impl FnOnce() -> Result<Statement, RepoError> + Send,
    (filters, answers): (usize, &'static [i64]),
) -> Path {
    Path {
        said,
        cases: cases(lab, || Ok(vec![statement()?])).await,
        filters,
        answers,
    }
}

/// The rows of `select` that `relation` reaches from `ada`, from `bob`, deleted, and from `eve`, of
/// org 2.
async fn of_each<K: RelationKind<To = Post>>(
    lab: &Lab,
    said: &'static str,
    select: fn() -> RepoSelect<Post>,
    relation: Relation<Author, K>,
    (filters, answers): (usize, &'static [i64]),
) -> Path {
    let sends = || {
        let sent = [1, 2, 3].map(|author| select().of(relation.clone(), author).statement());
        sent.into_iter().collect()
    };
    Path {
        said,
        cases: cases(lab, sends).await,
        filters,
        answers,
    }
}

/// What `relation` reaches from every row, whoever may read them, and what it adds to these.
async fn loaded<E: SoftDeletable, K: RelationKind, R: Send + 'static>(
    lab: &Lab,
    said: &'static str,
    relation: Relation<E, K, R>,
    (filters, answers): (usize, &'static [i64]),
) -> Path
where
    Vec<E>: Loadable<K::Added<R>, Of = E>,
{
    let rows = unit(lab.pool(), For::Job, async {
        Repo::<E>::unscoped().with_tombstones().all().await
    });
    let rows = rows.await.expect("every row");
    Path {
        said,
        cases: cases(lab, || {
            let sent = Repo::<E>::load(rows, relation).statement()?;
            Ok(sent.into_iter().collect())
        })
        .await,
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
    // One that moves by itself, as a sequence does through an undo, would miss every filter.
    for case in &path.cases {
        let again = answered(lab, case).await;
        assert_eq!(answered(lab, case).await, again, "{}: {case}", path.said);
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

/// On 110 a link its reader sees, and on each other post one they do not: it is deleted, or of org 2, or its tag is;
/// or it is the post.
const LINKS: &str = "DELETE FROM post_tag; INSERT INTO post_tag VALUES \
    (110, 1, 1, 0, true, NULL), (120, 2, 1, 0, true, now()), (130, 3, 2, 0, true, NULL), (140, 5, 1, 0, true, NULL), \
    (150, 7, 1, 0, true, NULL), (111, 1, 1, 0, true, NULL), (210, 1, 1, 0, true, NULL)";

/// The tags of each of those posts, 110 first.
async fn tagged(
    lab: &Lab,
    said: &'static str,
    relation: Relation<Post, BelongsToMany<Tag, PostTag>>,
    filters: usize,
) -> Path {
    let sends = || {
        let posts = [110, 111, 120, 130, 140, 150, 210].into_iter();
        let tags = || Repo::<Tag>::scoped(Read).order_by(Tag::id.asc());
        posts
            .map(|post| tags().of(relation.clone(), post).statement())
            .collect()
    };
    Path {
        said,
        cases: cases(lab, sends).await,
        filters,
        answers: &[1],
    }
}

const POSTS: &[i64] = &[100, 110, 120, 130, 140, 150];

/// Those of someone's.
const POSTS_BY: &[i64] = &[110, 120, 130, 140, 150];

/// Those of someone who stands, of either org.
const POSTS_BY_LIVE: &[i64] = &[110, 130, 150];

#[tokio::test]
async fn every_table_a_read_names_holds_the_filter_of_its_tenant_and_of_its_live_rows() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute(LINKS).await;
    let (posts, every) = (
        || Repo::<Post>::scoped(Read),
        || Repo::<Post>::unscoped().limit(None),
    );
    let authors = || Repo::<Author>::scoped(Read);
    // 110, 120 and 130 are live, by `ada`, by `bob`, deleted, and by `eve`, of org 2; and by `mal`
    // are 151, deleted, and 250, of org 2.
    let posted = || Author::posts.has(any_of([110, 120, 130, 151, 250]));
    let unposted = !Author::posts.has(any_of([110, 151, 250]));
    let last = posts().order_by(Post::id.desc()).limit(1);
    let comments = Repo::<Comment>::scoped(Read).filter(Comment::post.has(unbanned()));
    // 151, deleted, and 210, of org 2, come after the first of them.
    let mut walk = posts().chunks(4);
    let first = For::Caller(ability(|of| rules(of, 1)));
    let first = unit(lab.pool(), first, walk.next()).await;
    assert_eq!(first.expect("a piece").map(|posts| posts.len()), Some(4));
    let paths = [
        stated(&lab, "a piece", || walk.statement(), (2, &[140, 150])).await,
        stated(
            &lab,
            "locked",
            || posts().for_update().statement(),
            (2, POSTS),
        )
        .await,
        // The author is read by a statement of its own.
        stated(
            &lab,
            "locked, and what is beside it",
            || posts().with(Post::author).for_share().statement(),
            (2, POSTS),
        )
        .await,
        stated(
            &lab,
            "locked, a relation",
            || posts().filter(unbanned()).for_update().statement(),
            (4, &[110]),
        )
        .await,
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
            "what points to it",
            authors().filter(posted()),
            (4, &[1]),
        )
        .await,
        read(
            &lab,
            "none points to it",
            authors().filter(unposted),
            (4, &[5]),
        )
        .await,
        read(
            &lab,
            "the latest that points to it",
            authors().filter(Author::latest_post.has(any_of([110, 120, 130]))),
            (4, &[1]),
        )
        .await,
        read(
            &lab,
            "with the deleted, what points to it",
            Repo::<Author>::with_tombstones(Read).filter(posted()),
            (3, &[1, 2]),
        )
        .await,
        read(&lab, "joined", posts().with(Post::author), (4, POSTS)).await,
        read(
            &lab,
            "joined twice",
            // Those on the posts of either org, on deleted ones and on ones by an author out of reach.
            Repo::<Comment>::scoped(Read)
                .filter(Comment::id.lte(1500) | Comment::id.eq(2100))
                .with(Comment::post.with(Post::author)),
            (
                6,
                &[
                    1000, 1010, 1100, 1110, 1200, 1210, 1300, 1310, 1400, 1410, 1500, 2100,
                ],
            ),
        )
        .await,
        read(
            &lab,
            "chosen values, beside a joined row",
            posts()
                .select((Post::id, Post::title))
                .with(Post::author)
                .with(expression!("count(*) OVER ()" as i64)),
            (4, POSTS),
        )
        .await,
        read(
            &lab,
            "a value of a relation",
            posts().with(Post::author.select(Author::name)),
            (4, POSTS),
        )
        .await,
        read(
            &lab,
            "how many a relation reaches",
            authors().with(Author::posts.count()),
            (4, &[1, 5]),
        )
        .await,
        read(
            &lab,
            "what a page of a relation adds up to",
            authors().with(
                Author::posts
                    .order_by(Post::id.desc())
                    .limit(1)
                    .aggregate(Post::id.sum()),
            ),
            (4, &[1, 5]),
        )
        .await,
        read(
            &lab,
            "filtered by a value of a relation",
            posts().filter(Post::author.select(Author::name).is_not_null()),
            (4, &[110, 150]),
        )
        .await,
        read(
            &lab,
            "ordered by a value of a relation",
            posts()
                .order_by(Post::author.select(Author::name).desc().nulls_last())
                .limit(2),
            (4, &[110, 150]),
        )
        .await,
        read(
            &lab,
            "a value of a relation of a relation",
            Repo::<Comment>::scoped(Read)
                .filter(Comment::id.lte(1500) | Comment::id.eq(2100))
                .with(Comment::post.select(Post::author.select(Author::name))),
            (
                6,
                &[
                    1000, 1010, 1100, 1110, 1200, 1210, 1300, 1310, 1400, 1410, 1500, 2100,
                ],
            ),
        )
        .await,
        read(
            &lab,
            "whether a relation reaches one",
            authors().with(Author::posts.filter(any_of([110, 111, 151, 250])).exists()),
            (4, &[1, 5]),
        )
        .await,
        stated(
            &lab,
            "groups by a value of a relation",
            || {
                let groups = authors().group_by(Author::posts.count());
                groups.with(Author::id.count()).statement()
            },
            (4, &[1]),
        )
        .await,
        stated(
            &lab,
            "an aggregate of a value of a relation",
            || authors().aggregate(Author::posts.count().sum()).statement(),
            (4, &[2]),
        )
        .await,
        read(
            &lab,
            "one of a select by a value of a relation",
            posts().filter(
                Post::author_id.is_in(
                    authors()
                        .filter(
                            Author::posts
                                .aggregate(Post::id.max())
                                .is_in([110, 120, 130, 150]),
                        )
                        .select(Author::id),
                ),
            ),
            (6, &[110, 150]),
        )
        .await,
        stated(&lab, "a count", || posts().count().statement(), (2, &[6])).await,
        stated(
            &lab,
            "a count of a page",
            || posts().offset(3).limit(4).count().statement(),
            (2, &[3]),
        )
        .await,
        stated(
            &lab,
            "whether there is one",
            // One is deleted, and the other of org 2.
            || posts().filter(any_of([111, 210])).exists().statement(),
            (2, &[]),
        )
        .await,
        stated(
            &lab,
            "an aggregate",
            || posts().aggregate(Post::id.sum()).statement(),
            (2, &[750]),
        )
        .await,
        stated(
            &lab,
            "groups",
            || {
                let groups = posts().group_by(Post::id).with(Post::slug.max());
                groups.having(Post::id.count().eq(1)).statement()
            },
            (2, POSTS),
        )
        .await,
        stated(
            &lab,
            "groups a row may fail",
            || {
                let groups = posts().group_by(Post::id);
                let each = expression!("1 / {Post::id}" as i64);
                groups.with(each.max()).statement()
            },
            (2, POSTS),
        )
        .await,
        read(
            &lab,
            "with the deleted, joined",
            Repo::<Post>::with_tombstones(Read).with(Post::author),
            (3, &[]),
        )
        .await,
        read(
            &lab,
            "unscoped, joined",
            Repo::<Post>::unscoped().with(Post::author),
            (2, &[]),
        )
        .await,
        of_each(&lab, "of one", posts, Author::posts, (4, &[110])).await,
        of_each(
            &lab,
            "with the deleted, of one",
            || Repo::<Post>::with_tombstones(Read),
            Author::posts,
            (3, &[110, 111]),
        )
        .await,
        loaded(&lab, "loaded", Author::posts, (2, POSTS_BY)).await,
        loaded(
            &lab,
            "loaded, bounded",
            Author::posts.order_by(Post::id.desc()).limit(1),
            (2, POSTS_BY),
        )
        .await,
        loaded(
            &lab,
            "loaded, and joined there",
            Author::posts.with(Post::author),
            (4, POSTS_BY),
        )
        .await,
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
        // `ada` and `mal` are its authors: `bob`, by whom is 120, is deleted, and `eve`, by whom is
        // 130, of org 2.
        read(
            &lab,
            "one of a select",
            posts().filter(Post::author_id.is_in(authors().select(Author::id))),
            (4, &[110, 150]),
        )
        .await,
        // Asked twice, for a post of nobody is none of no author alone: `bob` and `eve` are out of
        // reach, so it is.
        read(
            &lab,
            "none of a select",
            posts().filter(
                Post::author_id.not_in(
                    authors()
                        .filter(Author::id.is_in([2, 3]))
                        .select(Author::id),
                ),
            ),
            (6, POSTS),
        )
        .await,
        read(
            &lab,
            "one of a select, and never null",
            Repo::<Comment>::scoped(Read).filter(
                Comment::post_id.is_in(posts().filter(any_of([110, 111, 210])).select(Post::id)),
            ),
            (4, &[1100]),
        )
        .await,
        read(
            &lab,
            "none of a select, and never null",
            Repo::<Comment>::scoped(Read)
                .filter(Comment::id.lt(1300) | Comment::id.eq(2100))
                .filter(Comment::post_id.not_in(posts().filter(!any_of([110])).select(Post::id))),
            (4, &[1010, 1100, 1110, 1210, 2100]),
        )
        .await,
        read(
            &lab,
            "one of the groups of a select",
            posts().filter(Post::author_id.is_in(authors().group_by(Author::id))),
            (4, &[110, 150]),
        )
        .await,
        read(
            &lab,
            "the value of a select",
            posts().filter(
                Post::author_id.eq(authors()
                    .filter(Author::id.gt(1))
                    .aggregate(Author::id.min())),
            ),
            (4, &[150]),
        )
        .await,
        read(
            &lab,
            "how many a select answers",
            posts().filter(Post::author_id.lt(authors().count())),
            (4, &[110]),
        )
        .await,
        read(
            &lab,
            "whether a select answers one",
            authors().filter(Author::banned.eq(posts().filter(any_of([111, 210])).exists())),
            (4, &[1]),
        )
        .await,
        read(
            &lab,
            "of everyone's, one of a caller's select",
            every().filter(Post::author_id.is_in(authors().select(Author::id))),
            (3, &[]),
        )
        .await,
        read(
            &lab,
            "of a caller's, one of everyone's select",
            posts().filter(Post::author_id.is_in(Repo::<Author>::unscoped().select(Author::id))),
            (3, POSTS_BY_LIVE),
        )
        .await,
        read(
            &lab,
            "of a caller's, one of a select with the deleted",
            posts().filter(
                Post::author_id.is_in(Repo::<Author>::with_tombstones(Read).select(Author::id)),
            ),
            (3, &[110, 120, 150]),
        )
        .await,
        stated(
            &lab,
            "a union",
            || {
                let last = posts().order_by(Post::id.desc()).limit(1).select(Post::id);
                let sides = posts().filter(any_of([110, 111, 210])).select(Post::id);
                sides
                    .union_all(last)
                    .union(authors().select(Author::id))
                    .statement()
            },
            (6, &[1, 110, 150, 5]),
        )
        .await,
        stated(
            &lab,
            "whether there is one, by a value of a relation",
            || {
                // One is deleted, one of org 2, one by `bob`, deleted, and one by `eve`, of org 2.
                let asked = posts().filter(any_of([111, 210, 120, 130]));
                let known = Post::author.select(Author::id).is_not_null();
                asked.filter(known).exists().statement()
            },
            (4, &[]),
        )
        .await,
        read(
            &lab,
            "of everyone's, one of a caller's select by a value of a relation",
            every().filter(
                Post::author_id.is_in(
                    authors()
                        .filter(
                            Author::posts
                                .aggregate(Post::id.max())
                                .is_in([110, 120, 130, 150]),
                        )
                        .select(Author::id),
                ),
            ),
            (5, &[]),
        )
        .await,
        read(
            &lab,
            "of a caller's, one of everyone's select by a value of a relation",
            posts().filter(
                Post::author_id.is_in(
                    Repo::<Author>::unscoped()
                        .filter(
                            Author::posts
                                .aggregate(Post::id.max())
                                .is_in([210, 220, 230, 250]),
                        )
                        .select(Author::id),
                ),
            ),
            (4, POSTS_BY_LIVE),
        )
        .await,
        loaded(
            &lab,
            "loaded, bounded, and a value of a relation there",
            Author::posts
                .order_by(Post::id.desc())
                .limit(1)
                .with(Post::comments.count()),
            (4, POSTS_BY),
        )
        .await,
        loaded(&lab, "linked", Post::tags, (4, &[110, 111, 210])).await,
        loaded(
            &lab,
            "linked, bounded",
            Post::tags.limit(1),
            (4, &[110, 111, 210]),
        )
        .await,
        read(
            &lab,
            "what a link reaches",
            posts().filter(Post::tags.exists()),
            (6, &[110]),
        )
        .await,
        read(
            &lab,
            "how many are linked",
            posts().with(Post::tags.count()),
            (6, POSTS),
        )
        .await,
        tagged(&lab, "linked to one", Post::pinned_tags, 6).await,
        read(&lab, "unscoped", every(), (1, &[])).await,
        read(
            &lab,
            "unscoped, what points to it",
            Repo::<Author>::unscoped().filter(Author::posts.has(any_of([110, 120, 151]))),
            (2, &[]),
        )
        .await,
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
    // The row chosen is the one read, so what holds the second holds the first already.
    let chosen = of_each(
        &lab,
        "of one, chosen",
        posts,
        Author::latest_post,
        (6, &[110]),
    )
    .await;
    unmissed(&mut lab, chosen, &mut report).await;
    let twice = [
        r#"of one, chosen: `t1."deleted_at" IS NULL` 0"#,
        r#"of one, chosen: `t1."org_id" = 1::int8` 1"#,
    ];
    assert_eq!(report.lines().collect::<Vec<_>>(), twice);
}

/// A post of `org` by `author`, inserted by one of org 1.
fn inserted(slug: &str, org: i64, author: i64) -> RepoInsert<Post> {
    let new = new(slug).set(Post::org_id, org);
    new.set(Post::author_id, author)
}

/// A draft, whose org and author its caller's grants give.
fn new(slug: &str) -> RepoInsert<Post> {
    let new = NewPost {
        slug: slug.into(),
        title: "New".into(),
    };
    Repo::insert(new).set(Post::status, PostStatus::Draft)
}

/// The posts `slugs` of `org` by `author`, inserted together by one of org 1.
fn several<const N: usize>(slugs: [&str; N], org: i64, author: i64) -> [NewRow<Post>; N] {
    slugs.map(|slug| {
        let (slug, title) = (slug.into(), "New".into());
        let new = NewPost { slug, title }.set(Post::status, PostStatus::Draft);
        new.set(Post::org_id, org).set(Post::author_id, author)
    })
}

/// A trigger that gives org 2 each post inserted.
const GIVEN_AWAY: &str = "\
    CREATE FUNCTION given() RETURNS trigger LANGUAGE plpgsql AS \
        'BEGIN NEW.org_id := 2; RETURN NEW; END'; \
    CREATE TRIGGER given BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION given(); ";

/// The same, that gives the author 2, who is deleted.
const LEFT_TO_BOB: &str = "\
    CREATE FUNCTION by_bob() RETURNS trigger LANGUAGE plpgsql AS \
        'BEGIN NEW.author_id := 2; RETURN NEW; END'; \
    CREATE TRIGGER by_bob BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION by_bob(); ";

/// The same of the post 110 as it is updated.
const MOVED_TO_BOB: &str = "\
    CREATE FUNCTION to_bob() RETURNS trigger LANGUAGE plpgsql AS \
        'BEGIN NEW.author_id := 2; RETURN NEW; END'; \
    CREATE TRIGGER to_bob BEFORE UPDATE ON post FOR EACH ROW WHEN (OLD.id = 110) \
        EXECUTE FUNCTION to_bob(); ";

/// The rows a write finds, in each of its cases; what it leaves of them; and, in an upsert, what
/// it would insert.
#[tokio::test]
async fn every_table_a_write_names_holds_the_filter_of_its_tenant_and_of_its_live_rows() {
    let mut lab = Lab::holding(BLOG).await;
    // 110 is by `ada`, 120 by `bob`, deleted, 130 by `eve`, of org 2, 111 deleted, 210 org 2's.
    let change = |id| Repo::<Post>::update(id).set(Post::title, "New");
    let update = cases(&lab, || {
        let found = [110, 111, 120, 210].map(|id| change(id).statement());
        // An org a grant refuses of itself is sent only where the database computes it.
        let org = expression!("{2_i64}" as i64);
        let left = change(110).set(Post::org_id, org).statement();
        let sent: Result<Vec<_>, _> = found.into_iter().chain([left]).collect();
        Ok(sent?.into_iter().flatten().collect())
    });
    let mut update = update.await;
    update.push(format!("{MOVED_TO_BOB}{}", update[0]));
    let by = |id, author| change(id).set(Post::author_id, author);
    let counted = || {
        let count = Post::comments.count();
        expression!("{count}::text" as String)
    };
    let update_counted = cases(&lab, || {
        // `ada`'s, a deleted one, `bob`'s, `eve`'s and org 2's.
        let found = [110, 111, 120, 130, 210].map(|id| {
            let change = Repo::<Post>::update(id).set(Post::title, counted());
            change.statement()
        });
        let org = expression!("{2_i64}" as i64);
        let left = change(110)
            .set(Post::title, counted())
            .set(Post::org_id, org);
        let sent: Result<Vec<_>, _> = found.into_iter().chain([left.statement()]).collect();
        Ok(sent?.into_iter().flatten().collect())
    });
    let mut update_counted = update_counted.await;
    update_counted.push(format!("{MOVED_TO_BOB}{}", update_counted[0]));
    let update_key = cases(&lab, || {
        // The key is `ada`'s, `bob`'s and `eve`'s, then hers for a post not found.
        let asked = [(110, 1), (110, 2), (110, 3), (111, 1), (120, 1), (210, 1)];
        let asked = asked.map(|(id, author)| by(id, author).statement());
        let org = expression!("{2_i64}" as i64);
        let left = by(110, 1).set(Post::org_id, org).statement();
        let sent: Result<Vec<_>, _> = asked.into_iter().chain([left]).collect();
        Ok(sent?.into_iter().flatten().collect())
    });
    let mut update_key = update_key.await;
    update_key.push(format!("{MOVED_TO_BOB}{}", update_key[0]));
    let many = cases(&lab, || {
        // 130 would be given to org 2, and 110 to `bob`.
        let moved = |rows: RepoUpdateMany<Post>, author: Option<i64>| {
            let org =
                expression!("CASE WHEN {Post::id} = 130 THEN 2 ELSE {Post::org_id} END" as i64);
            let moved = rows.set(Post::org_id, org);
            moved.set_if_some(Post::author_id, author).statement()
        };
        let every = || Repo::<Post>::update_many(any_of([110, 111, 120, 130, 210]));
        let first = every().order_by(Post::id.asc()).limit(9);
        let sent = [
            moved(first, None)?,
            moved(every(), None)?,
            moved(every(), Some(1))?,
            moved(every(), Some(2))?,
            moved(every(), Some(3))?,
        ];
        Ok(sent.into_iter().flatten().collect())
    });
    let mut many = many.await;
    for held in &mut many {
        held.insert_str(0, MOVED_TO_BOB);
    }
    let many_key = many.split_off(2);
    let many_alone = many.pop().expect("two of them");
    let bounded = many;
    let many_said = cases(&lab, || {
        // 1301 is deleted and 1302 of org 2; of 130, 1300 alone is said to one of org 1.
        let said = |of_130: &[i64]| {
            let of = [1100, 1110, 1200, 2100].iter().chain(of_130);
            let of = of.map(|id| Comment::id.eq(*id)).reduce(|a, b| a | b);
            let said = Post::comments.has(of.expect("a condition"));
            let found = any_of([110, 111, 120, 130, 210]) & said;
            let org =
                expression!("CASE WHEN {Post::id} = 130 THEN 2 ELSE {Post::org_id} END" as i64);
            Repo::<Post>::update_many(found)
                .set(Post::org_id, org)
                .statement()
        };
        let sent = [said(&[1301, 1302])?, said(&[1300])?];
        Ok(sent.into_iter().flatten().collect())
    });
    let mut many_said = many_said.await;
    for held in &mut many_said {
        held.insert_str(0, MOVED_TO_BOB);
    }
    let insert = cases(&lab, || {
        // By `ada`, by `bob` and by `eve`.
        [1, 2, 3]
            .map(|by| inserted("new", 1, by).statement())
            .into_iter()
            .collect()
    });
    let mut insert = insert.await;
    let insert_many = cases(&lab, || {
        let by = |by| Repo::insert_many(several(["new", "newer"], 1, by)).statements();
        Ok([by(1)?, by(2)?, by(3)?].concat())
    });
    let mut insert_many = insert_many.await;
    let met_by_many = cases(&lab, || {
        let slugs = ["p110", "p210", "p111", "new"];
        let sent = Repo::insert_many(several(slugs, 1, 1)).or_existing(Post::slug);
        // The read of those it meets, after the insert of the others.
        Ok(sent.statements()?.split_off(1))
    });
    let met_by_many = met_by_many.await;
    let upsert = cases(&lab, || {
        let met = |slug, org, by| inserted(slug, org, by).or_update(Post::slug);
        let told = [("new", 1, 1), ("new", 1, 2), ("new", 1, 3), ("p110", 1, 1)];
        let told = told.map(|(slug, org, by)| met(slug, org, by).statement());
        // The post of another org's, of a deleted author's, and given away.
        let own = || met("p110", 1, 1).set(Post::title, "New");
        let others = ["p210", "p120"].map(|slug| met(slug, 1, 1).statement());
        let given = [
            own()
                .set(Post::org_id, expression!("{2_i64}" as i64))
                .statement(),
            own().statement(),
        ];
        let deleted = met("p111", 1, 1).statement();
        let sent = told.into_iter().chain(others).chain(given);
        sent.chain([deleted]).collect()
    });
    let upsert_key = cases(&lab, || {
        // Inserted by the first, and the post met given to the second, whom its caller reads too.
        let met = |slug, by, to| {
            let met = inserted(slug, 1, by).or_update(Post::slug);
            met.set(Post::author_id, to)
        };
        let told = [
            ("new", 1, 5),
            ("new", 2, 1),
            ("new", 3, 1),
            ("new", 1, 2),
            ("new", 1, 3),
            ("p110", 5, 1),
            ("p210", 1, 5),
            ("p120", 1, 5),
        ];
        let told = told.map(|(slug, by, to)| met(slug, by, to).statement());
        let given = [
            met("p110", 5, 1)
                .set(Post::org_id, expression!("{2_i64}" as i64))
                .statement(),
            met("p110", 5, 1).statement(),
        ];
        let deleted = met("p111", 1, 5).statement();
        let sent = told.into_iter().chain(given);
        sent.chain([deleted]).collect()
    });
    let upsert_many = cases(&lab, || {
        let met = |slugs, by| Repo::insert_many(several(slugs, 1, by)).or_update(Post::slug);
        let own = || met(["p110", "new"], 1).set(Post::title, "New");
        let sent = [
            met(["new", "newer"], 1),
            met(["new", "newer"], 2),
            met(["new", "newer"], 3),
            met(["p110", "new"], 1),
            met(["p210", "new"], 1),
            met(["p120", "new"], 1),
            own().set(Post::org_id, expression!("{2_i64}" as i64)),
            own(),
            met(["p111", "new"], 1),
        ];
        let sent = sent.map(|upsert| upsert.statements());
        let sent: Result<Vec<_>, _> = sent.into_iter().collect();
        Ok(sent?.concat())
    });
    let (mut upsert, mut upsert_key) = (upsert.await, upsert_key.await);
    let mut upsert_many = upsert_many.await;
    for upsert in [&mut upsert, &mut upsert_key, &mut upsert_many] {
        // 111 is met where an index of every row stands beside the one of the live ones.
        let deleted = upsert.pop().expect("the last of them");
        let own = upsert.pop().expect("the one before it");
        upsert.push(format!("CREATE UNIQUE INDEX ON post (slug); {deleted}"));
        upsert.push(format!("{MOVED_TO_BOB}{own}"));
    }
    for new in [
        &mut insert,
        &mut insert_many,
        &mut upsert,
        &mut upsert_key,
        &mut upsert_many,
    ] {
        // One of org 1's, by `ada`, as it is sent, and another's as it is kept.
        for trigger in [GIVEN_AWAY, LEFT_TO_BOB] {
            new.push(format!("{trigger}{}", new[0]));
        }
        // An undo gives a sequence nothing back, but where the sequence itself was altered.
        for case in new {
            case.insert_str(0, "ALTER TABLE post ALTER id RESTART WITH 500; ");
        }
    }
    let path = |said, cases, filters| Path {
        said,
        cases,
        filters,
        answers: &[],
    };
    let paths = [
        // What it finds: three filters. What it leaves: two.
        path("update", update, 5),
        // The author it points to is asked for before.
        path("update, a key", update_key, 7),
        path("update, a value of a relation", update_counted, 7),
        path("update many", vec![many_alone], 5),
        path("update many, a key", many_key, 7),
        path("update many, what points to them", many_said, 7),
        path("update the first", bounded, 5),
        // The author it points to, and what it leaves.
        path("insert", insert, 4),
        path("insert many", insert_many, 4),
        path("insert many, the rows met", met_by_many, 2),
        // The author it points to, its key's index, what it finds, what it inserts, what it leaves.
        path("upsert", upsert, 10),
        path("upsert, a key set", upsert_key, 12),
        path("upsert many", upsert_many, 10),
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

/// Rules on a post by its author, and on a comment by its post's: `ada`, 1, is not banned, and
/// `mal`, 5, is.
fn by_the_author(asks: usize) -> For {
    let by = |banned: bool| Post::author.has(Author::banned.eq(banned));
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        if asks == 1 {
            org.can(Manage, Post).when(!by(true));
            org.can(Manage, Comment).when(!Comment::post.has(by(true)));
            return;
        }
        org.can(Manage, (Post, Comment));
        // Barred where the author is banned, then where none who is not stands.
        let barred = match asks {
            0 => by(true),
            2 => !!by(true),
            _ => !by(false),
        };
        org.cannot(Manage, Post).when(barred.clone());
        org.cannot(Manage, Comment).when(Comment::post.has(barred));
    }))
}

/// A related row a soft delete stamped opens nothing: a denial still finds it, and a grant no more.
#[tokio::test]
async fn deleting_what_a_rule_asks_of_lifts_no_denial_and_opens_no_grant() {
    for asks in 0..4 {
        let mut lab = Lab::holding(BLOG).await;
        let read = async |lab: &Lab| {
            let posts = unit(lab.pool(), by_the_author(asks), async {
                let of =
                    || Post::id.eq(110) | Post::id.eq(111) | Post::id.eq(150) | Post::id.eq(151);
                let posts = Repo::<Post>::with_tombstones(Read)
                    .filter(of())
                    .all()
                    .await?;
                let on = Comment::post_id.eq(110) | Comment::post_id.eq(150);
                let comments = Repo::<Comment>::scoped(Read).filter(on).all().await?;
                let comments = comments.iter().map(|comment| comment.post_id);
                Ok((ids(&posts), comments.collect::<Vec<_>>()))
            });
            posts.await.expect("answers")
        };
        assert_eq!(read(&lab).await, (vec![110, 111], vec![110]), "{asks}");
        lab.execute(
            "UPDATE author SET deleted_at = now();
             CREATE FUNCTION his() RETURNS trigger LANGUAGE plpgsql AS
                 'BEGIN NEW.author_id := 5; RETURN NEW; END';
             CREATE TRIGGER his BEFORE INSERT ON post FOR EACH ROW EXECUTE FUNCTION his()",
        )
        .await;
        // The last asks for an author who stands: with none, it bars them all.
        let left = match asks {
            3 => (vec![], vec![]),
            _ => (vec![110, 111], vec![110]),
        };
        assert_eq!(read(&lab).await, left, "{asks}");
        let kept = unit(lab.pool(), by_the_author(asks), async {
            for id in [150, 151] {
                let erased = Repo::<Post>::delete(id).await;
                assert!(
                    matches!(erased, Err(RepoError::NotFound)),
                    "{asks}: {erased:?}"
                );
            }
            let updated = Repo::<Post>::update(150).set(Post::title, "Over").await;
            assert!(matches!(updated, Err(RepoError::NotFound)), "{asks}");
            // The trigger gives it to him.
            let his = new("his").set(Post::author_id, None);
            assert_eq!(forbidden(his.await), ["author_id"]);
            Ok(())
        });
        assert!(matches!(kept.await, Err(Failed::Unit(_))), "{asks}");
    }
}

/// What a caller asks is of the live rows they read, a `!` before it or not: it opens nothing.
#[tokio::test]
async fn a_callers_own_filter_reaches_no_deleted_row_through_a_relation() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("UPDATE author SET deleted_at = now() WHERE id = 5")
        .await;
    let caller = For::Caller(ability(|of| rules(of, 1)));
    let found = unit(lab.pool(), caller, async {
        let banned = || Post::author.has(Author::banned.eq(true));
        let his = Repo::<Post>::scoped(Read).filter(banned()).all().await?;
        let others = Repo::<Post>::scoped(Read).filter(!banned()).all().await?;
        Ok((ids(&his), ids(&others)))
    });
    let all = vec![100, 110, 120, 130, 140, 150];
    assert_eq!(found.await.expect("answers"), (vec![], all));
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
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute(LINKS).await;
    let own = || For::Caller(ability(of_its_authors));
    let read = unit(lab.pool(), own(), async {
        let posts = Repo::<Post>::scoped(Read).filter(failing()).all().await?;
        let comments = Repo::<Comment>::scoped(Read).filter(Comment::post.has(failing()));
        Ok((posts.len(), comments.all().await?.len()))
    });
    assert_eq!(read.await.expect("answers"), (4, 8));
    // `mal`, by whom the last is, is no author to who reads the one of 110 alone.
    let hers = For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Post);
        let hers = Author::posts.has(Post::id.eq(110));
        org.can(Read, Author).when(hers);
    }));
    let joined = unit(lab.pool(), hers, async {
        let by = Post::author.filter(condition!("1 / ({Author::id} - 5) = 0"));
        let posts = Repo::<Post>::scoped(Read).with(by).all().await?;
        let by = posts.iter().filter_map(|(_, by)| Some(by.as_ref()?.id));
        Ok(by.collect::<Vec<_>>())
    });
    assert_eq!(joined.await.expect("answers"), [1]);
    // The tags 5 and 7 are out of reach, as are the links in the places 5 and 7.
    lab.execute(
        "INSERT INTO post_tag VALUES (110, 4, 1, 5, false, now()), (110, 6, 2, 7, false, NULL)",
    )
    .await;
    let reader = For::Caller(ability(|rules| {
        rules.tenant(1).can(Read, (Post, Tag, PostTag));
    }));
    let linked = unit(lab.pool(), reader, async {
        let posts = || Repo::<Post>::scoped(Read).order_by(Post::id.asc());
        let tag =
            || -> Condition<Tag> { condition!("1 / (({Tag::id} - 5) * ({Tag::id} - 7)) = 0") };
        let link = || -> Condition<PostTag> {
            condition!("1 / (({PostTag::position} - 5) * ({PostTag::position} - 7)) = 0")
        };
        let mut told = Vec::new();
        for relation in [
            Post::tags.filter(tag()),
            Post::tags.filter(link()),
            Post::tags.filter(tag()).limit(1),
            Post::tags.filter(link()).limit(1),
        ] {
            let read = posts().with(relation.clone()).all().await?;
            told.push(
                read.iter()
                    .filter(|(_, tags)| !tags.is_empty())
                    .map(|(post, _)| post.id)
                    .collect(),
            );
            told.push(
                posts()
                    .filter(relation.exists())
                    .select(Post::id)
                    .all()
                    .await?,
            );
            assert_eq!(
                Repo::<Tag>::scoped(Read)
                    .of(relation, 110)
                    .select(Tag::id)
                    .all()
                    .await?,
                [1]
            );
        }
        told.push(
            posts()
                .filter(Post::tags.has(tag()))
                .select(Post::id)
                .all()
                .await?,
        );
        told.push(
            posts()
                .filter(Post::tags.has(link()))
                .select(Post::id)
                .all()
                .await?,
        );
        Ok(told)
    });
    let linked: Vec<Vec<i64>> = linked.await.expect("answers");
    assert!(linked.iter().all(|told| *told == [110]), "{linked:?}");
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

#[tokio::test]
async fn a_row_its_caller_may_not_reach_fails_no_select_they_ask() {
    let mut lab = Lab::holding(BLOG).await;
    let own = || For::Caller(ability(of_its_authors));
    // 130 and 131 again, by what is computed of them.
    let share = || expression!("1 / (({Post::id} - 130) * ({Post::id} - 131))" as i64);
    let posts = || Repo::<Post>::scoped(Read);
    let ways: [&dyn Fn() -> Condition<Comment>; 9] = [
        &|| Comment::post_id.is_in(posts().filter(failing()).select(Post::id)),
        &|| Comment::pinned_by.not_in(posts().filter(failing()).select(Post::id)),
        &|| Comment::id.is_in(posts().select(share())),
        &|| Comment::id.not_in(posts().select(share())),
        &|| Comment::pinned_by.is_in(posts().select(share())),
        &|| Comment::pinned_by.eq(1) & Comment::pinned_by.not_in(posts().select(share())),
        &|| Comment::id.is_in(posts().group_by(share())),
        &|| Comment::id.is_in(posts().group_by(Post::id).having(share().max().lt(9))),
        &|| Comment::id.is_in(posts().order_by(share().desc()).limit(2).select(Post::id)),
    ];
    for plan in PLANS {
        set(&mut lab, plan).await;
        for (way, asked) in ways.iter().enumerate() {
            let read = Repo::<Comment>::scoped(Read).filter(asked());
            let read = unit(lab.pool(), own(), async {
                let found = read.clone().all().await?.len();
                Ok((found, read.for_update().all().await?.len()))
            });
            let read = read.await;
            assert!(
                matches!(read, Ok((found, locked)) if found == locked),
                "{plan}: {way}: {read:?}"
            );
        }
        // Nor what is looked for in one.
        for asked in [
            share().is_in(posts().select(Post::id)),
            !share().is_in(posts().select(Post::author_id)),
        ] {
            let read = unit(lab.pool(), own(), posts().filter(asked).all()).await;
            assert!(read.is_ok(), "{plan}: {read:?}");
        }
    }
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
    #[column(generated = virtual)]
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

/// Another reading of `comment`, on a post that weighs what the server computes.
#[expect(dead_code, reason = "a few of its fields are asked of")]
#[entity(table = "comment")]
struct Noted {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    post_id: i64,
    #[relation(on_delete = cascade)]
    post: BelongsTo<Weighed>,
    reply_to: Option<i64>,
    #[relation(key = reply_to, on_delete = cascade)]
    replied: BelongsTo<Noted>,
    deleted_at: Option<Timestamp>,
}

/// Joined to another, a row is computed before what holds it to its reader is asked.
#[tokio::test]
async fn a_generated_column_fails_no_row_read_beside_another() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "ALTER TABLE post ADD weight bigint
             GENERATED ALWAYS AS (coalesce(1 / ((id - 130) * (id - 131)), 0)) VIRTUAL;
         INSERT INTO author (id, org_id, name) SELECT id, 1 + id % 2, 'one'
             FROM generate_series(1000, 1099) AS id;
         INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at)
             SELECT id, 1, 1000 + id % 100, id, 'One', now(), now()
             FROM generate_series(1000, 1999) AS id;
         INSERT INTO comment (id, org_id, post_id, reply_to, body)
             SELECT id, 1, id / 10, nullif(id - 10, 9990), 'one'
             FROM generate_series(10000, 19999, 10) AS id;
         ANALYZE",
    )
    .await;
    let by_relation = || Weighed::author.has(Author::org_id.eq(1));
    let by_select = || {
        let ours = Repo::<Author>::unscoped().filter(Author::org_id.eq(1));
        Weighed::author_id.is_in(ours.select(Author::id))
    };
    let policies: [&dyn Fn() -> Condition<Weighed>; 2] = [&by_relation, &by_select];
    let mut failed = Vec::new();
    for plan in PLANS {
        set(&mut lab, plan).await;
        for (asks, when) in policies.iter().enumerate() {
            let own = || {
                For::Caller(ability(|rules| {
                    rules.can(Read, (Author, Noted));
                    rules.can((Read, Update), Weighed).when(when());
                }))
            };
            let notes = || Repo::<Noted>::scoped(Read);
            let posts = || Repo::<Weighed>::scoped(Read);
            // A value of each is asked by itself, by workers of its own under half of these plans.
            let few = || notes().filter(Noted::id.lt(10_000));
            let weight = || Noted::post.select(Weighed::weight);
            let ways: Vec<(&str, Asking)> = vec![
                ("beside", all_of(notes().with(Noted::post))),
                (
                    "beside one beside",
                    all_of(notes().with(Noted::replied.with(Noted::post))),
                ),
                (
                    "beside a value",
                    all_of(notes().select(Noted::id).with(Noted::post)),
                ),
                (
                    "a value of the one",
                    all_of(few().with(Noted::post.select(Weighed::weight))),
                ),
                (
                    "a value of the one of one beside",
                    all_of(few().with(Noted::replied.with(weight()))),
                ),
                (
                    "a value of the one beside",
                    all_of(few().with(Noted::post).with(weight())),
                ),
                (
                    "in an order by a value of the one",
                    all_of(few().order_by(weight().desc().nulls_last()).limit(9)),
                ),
                (
                    "filtered by a value of the one",
                    all_of(few().filter(weight().gte(0) | weight().is_null())),
                ),
                (
                    "groups by a value of the one",
                    groups(few().group_by(weight())),
                ),
                (
                    "the most of a value of the one",
                    sent(few().aggregate(weight().max())),
                ),
                (
                    "whether the one meets a condition",
                    all_of(few().with(Noted::post.has(Weighed::weight.gte(0)))),
                ),
                (
                    "in an order by a condition",
                    all_of(posts().order_by(Weighed::weight.gte(0).desc())),
                ),
                (
                    "locked by a value of the one",
                    sent(few().filter(weight().gte(0)).for_update().all()),
                ),
                (
                    "a value of the one through a select",
                    all_of(few().filter(
                        Noted::post_id.is_in(few().select(Noted::post.select(Weighed::id))),
                    )),
                ),
                (
                    "beside one locked",
                    sent(notes().with(Noted::post).for_update().all()),
                ),
                (
                    "for rows read",
                    Box::pin(async move {
                        let read = notes().all().await?;
                        Repo::<Noted>::load(read, Noted::post).await.map(drop)
                    }),
                ),
                (
                    "a side of a union",
                    sent(posts().union(posts()).order_by(Weighed::weight.asc()).all()),
                ),
                ("locked", sent(posts().for_update().all())),
                (
                    "written",
                    sent(Repo::<Weighed>::update(110).set(Weighed::title, "New")),
                ),
            ];
            for (said, way) in ways {
                let read = unit(lab.pool(), own(), way).await;
                if let Err(why) = read {
                    failed.push(format!("{plan}: {asks}: {said}: {why:?}"));
                }
            }
        }
        // Whoever reads, a row no one asked for.
        let read = unit(lab.pool(), For::Job, async {
            let others = Noted::post.filter(Weighed::author_id.ne(3));
            Repo::<Noted>::unscoped().with(others).all().await
        });
        match read.await {
            Ok(read) => assert!(read.iter().any(|(_, post)| post.is_some())),
            Err(why) => failed.push(format!("{plan}: everyone's: {why:?}")),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Another reading of `post_tag`, of posts that weigh what the server computes.
#[expect(dead_code, reason = "a few of its fields are asked of")]
#[entity(table = "post_tag")]
struct Filing {
    #[column(key)]
    post_id: i64,
    #[relation(on_delete = cascade)]
    post: BelongsTo<Weighed>,
    #[column(key)]
    tag_id: i64,
    #[relation(on_delete = cascade)]
    tag: BelongsTo<Theme>,
    #[column(tenant)]
    org_id: i64,
    position: i64,
    deleted_at: Option<Timestamp>,
}

/// Another reading of `tag`, on those posts.
#[expect(dead_code, reason = "a few of its fields are asked of")]
#[entity(table = "tag")]
struct Theme {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    #[relation(key = (tag_id, post_id))]
    posts: BelongsToMany<Weighed, Filing>,
    deleted_at: Option<Timestamp>,
}

/// The row a link points to is joined to it, and needed: a row out of reach is computed for none.
#[tokio::test]
async fn a_generated_column_fails_no_row_read_through_a_link() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute(
        "ALTER TABLE post ADD weight bigint
             GENERATED ALWAYS AS (coalesce(1 / ((id - 130) * (id - 131)), 0)) VIRTUAL;
         INSERT INTO post (id, org_id, author_id, slug, title, created_at, updated_at)
             SELECT id, 1, 1, id, 'One', now(), now() FROM generate_series(1000, 1099) AS id;
         INSERT INTO post_tag SELECT id, 1 + id % 3, 1, id % 7 FROM generate_series(1000, 1099) AS id;
         ANALYZE",
    )
    .await;
    let by_relation = || Weighed::author.has(Author::org_id.eq(1));
    let by_select = || {
        let ours = Repo::<Author>::unscoped().filter(Author::org_id.eq(1));
        Weighed::author_id.is_in(ours.select(Author::id))
    };
    let policies: [&dyn Fn() -> Condition<Weighed>; 2] = [&by_relation, &by_select];
    let mut failed = Vec::new();
    for plan in PLANS {
        set(&mut lab, plan).await;
        for (asks, when) in policies.iter().enumerate() {
            let own = || {
                For::Caller(ability(|rules| {
                    rules.can(Read, (Author, Theme, Filing));
                    rules.can(Read, Weighed).when(when());
                }))
            };
            let themes = || Repo::<Theme>::scoped(Read);
            let light = || Weighed::weight.gte(0);
            let heaviest = || Weighed::weight.desc();
            let weight = || Filing::post.select(Weighed::weight);
            let share =
                || expression!("1 / (({Weighed::id} - 130) * ({Weighed::id} - 131))" as i64);
            let ways: Vec<(&str, Asking)> = vec![
                ("linked", all_of(themes().with(Theme::posts))),
                (
                    "linked, with the link and what is beside the row",
                    all_of(themes().with(Theme::posts.with(Filing).with(Weighed::author))),
                ),
                (
                    "linked, kept by it",
                    all_of(themes().with(Theme::posts.filter(light()))),
                ),
                (
                    "linked, in its order",
                    all_of(themes().with(Theme::posts.order_by(heaviest()))),
                ),
                (
                    "linked, bounded in its order",
                    all_of(themes().with(Theme::posts.order_by(heaviest()).limit(2))),
                ),
                (
                    "linked, with a value computed of it",
                    all_of(themes().with(Theme::posts.with(share()))),
                ),
                (
                    "linked, bounded, with a value computed of it",
                    all_of(themes().with(Theme::posts.limit(2).with(share()))),
                ),
                (
                    "a value of the links",
                    all_of(themes().with(Theme::posts.aggregate(weight().max()))),
                ),
                (
                    "whether one meets it",
                    all_of(themes().filter(Theme::posts.has(light()))),
                ),
                (
                    "whether one of the first meets it",
                    all_of(themes().filter(Theme::posts.limit(2).has(light()))),
                ),
                (
                    "of one",
                    all_of(Repo::<Weighed>::scoped(Read).of(Theme::posts.filter(light()), 1)),
                ),
                (
                    "of one, in its order",
                    all_of(Repo::<Weighed>::scoped(Read).of(Theme::posts.order_by(heaviest()), 1)),
                ),
                (
                    "for rows read",
                    Box::pin(async move {
                        let read = themes().all().await?;
                        Repo::<Theme>::load(read, Theme::posts).await.map(drop)
                    }),
                ),
            ];
            for (said, way) in ways {
                if let Err(why) = unit(lab.pool(), own(), way).await {
                    failed.push(format!("{plan}: {asks}: {said}: {why:?}"));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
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
    let own = || For::Caller(ability(of_its_authors));
    let first = unit(lab.pool(), own(), async {
        let by = expression!("1 / ({Post::id} - 130)" as i64);
        Repo::<Post>::scoped(Read).order_by(by.asc()).one().await
    });
    assert_eq!(first.await.expect("rows").map(|post| post.id), Some(110));
    // Nor the order that chooses a row of a relation, which today's server asks after the filter.
    let chosen = unit(lab.pool(), own(), async {
        let last = || {
            let by = expression!("1 / ({Post::id} - 130)" as i64);
            Author::posts.order_by(by.asc()).limit(1)
        };
        let asked = Repo::<Author>::scoped(Read).filter(last().has(Post::id.eq(110)));
        let of = Repo::<Post>::scoped(Read).of(last(), 1);
        Ok([asked.statement()?, of.statement()?])
    });
    for statement in chosen.await.expect("statements") {
        let text = unqualified(statement.text());
        assert!(text.contains("ORDER BY CASE WHEN "), "{text}");
    }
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
            posts(Read).of(Author::posts, 1).statement()?,
        ])
    });
    let read = read.await;
    lab.execute("SET enable_seqscan = off").await;
    for (index, column, text) in [
        ("the_tenants", "org_id", &read[0]),
        ("the_columns", "slug", &read[1]),
        ("the_authors", "author_id", &read[2]),
    ] {
        lab.execute(&format!("CREATE INDEX {index} ON post ({column})"))
            .await;
        let plan = lab.tried(&format!("EXPLAIN {text}")).await.expect("a plan");
        assert!(plan.concat().concat().contains(index), "{plan:#?}");
    }
}

/// What `body` answers for a caller whom two policies hold, whichever was asked first.
async fn held_to_both<T: Send>(
    lab: &Lab,
    policies: fn() -> [Ability; 2],
    first: usize,
    body: impl Future<Output = Result<T, RepoError>> + Send,
) -> Result<T, Failed> {
    let mut policies = policies();
    policies.rotate_left(first);
    let [one, other] = policies;
    let both = with_ability(other.into(), body);
    unit(lab.pool(), For::Caller(one), both).await
}

/// The posts of org 1, and those of author 1. Both hold 110 and the deleted 111 alone: 100 and 101
/// are of nobody, which the second compares with a null, and 210 of org 2.
fn org_and_author() -> [Ability; 2] {
    [
        ability(|rules| rules.tenant(1).can(Manage, (Author, Post, Comment))),
        ability(|rules| {
            rules.can(Read, Author).when(Author::name.ne("ada"));
            rules
                .can((Create, Read, Update, Delete), Post)
                .when(Post::author_id.eq(1));
        }),
    ]
}

fn ids(posts: &[Post]) -> Vec<i64> {
    posts.iter().map(|post| post.id).collect()
}

/// That `write` is refused naming `columns`, and its unit with it.
async fn refuses<T: Send>(
    lab: &Lab,
    policies: fn() -> [Ability; 2],
    first: usize,
    write: impl IntoFuture<Output = Result<T, RepoError>, IntoFuture: Send> + Send,
    columns: &[&str],
) {
    let kept = held_to_both(lab, policies, first, async {
        assert_eq!(forbidden(write.await), columns);
        Ok(())
    });
    assert!(matches!(kept.await, Err(Failed::Unit(_))));
}

#[tokio::test]
async fn a_row_two_policies_hold_is_read_where_each_reads_it() {
    let lab = Lab::holding(BLOG).await;
    for first in 0..2 {
        let read = held_to_both(&lab, org_and_author, first, async {
            let posts = Repo::<Post>::all().await?;
            let mut deleted = Repo::<Post>::with_tombstones(Read).all().await?;
            deleted.extend(Repo::<Post>::scoped(Delete).all().await?);
            let mut found = Vec::new();
            for id in [100, 110, 130, 210] {
                found.extend(Repo::<Post>::find_by_id(id).await?);
            }
            // The second reads no comment, and not the author by whom the first finds 110.
            let comments = Repo::<Comment>::all().await?;
            let by_ada = Repo::<Post>::scoped(Read).filter(Post::author.has(Author::id.eq(1)));
            assert_eq!((comments.len(), by_ada.all().await?.len()), (0, 0));
            Ok([ids(&posts), ids(&deleted), ids(&found)])
        });
        let read = read.await.expect("answers");
        assert_eq!(read, [vec![110], vec![110, 111, 110, 111], vec![110]]);
    }
}

#[tokio::test]
async fn a_row_two_policies_hold_is_written_where_each_writes_it_and_would_still() {
    for first in 0..2 {
        let lab = Lab::holding(BLOG).await;
        // Left as one policy would have it, and not as the other: a null is no author of theirs.
        let own = || Repo::<Post>::update(110);
        let every = || Repo::<Post>::update_many(Post::id.gt(0));
        refuses(
            &lab,
            org_and_author,
            first,
            own().set(Post::org_id, 2),
            &["org_id"],
        )
        .await;
        // Whichever policy holds it elsewhere, no slug held there is told.
        let held = || new("p210").set(Post::org_id, 2);
        refuses(&lab, org_and_author, first, held(), &["org_id"]).await;
        for by in [Some(3), None] {
            let theirs = own().set(Post::slug, "p210").set(Post::author_id, by);
            refuses(&lab, org_and_author, first, theirs, &["author_id"]).await;
            let given = own().set(Post::author_id, by);
            refuses(&lab, org_and_author, first, given, &["author_id"]).await;
            let given = every().set(Post::author_id, by);
            refuses(&lab, org_and_author, first, given, &["author_id"]).await;
        }

        let write = held_to_both(&lab, org_and_author, first, async {
            for id in [100, 130, 210] {
                let updated = Repo::<Post>::update(id).set(Post::title, "Over").await;
                let deleted = Repo::<Post>::delete(id).await;
                let stamped = Repo::<Post>::soft_delete(id).await;
                let restored = Repo::<Post>::restore(id + 1).await;
                for none in [updated.map(drop), deleted, stamped, restored.map(drop)] {
                    assert!(matches!(none, Err(RepoError::NotFound)), "{id}: {none:?}");
                }
            }
            let own = Repo::<Post>::update(110).set(Post::title, "Own").await?;
            assert_eq!(own.title, "Own");
            let every = || Post::id.gt(0);
            Ok([
                Repo::<Post>::update_many(every())
                    .set(Post::title, "Own")
                    .await?,
                Repo::<Post>::soft_delete_many(every()).await?,
                Repo::<Post>::restore_many(Post::id.eq(110) | Post::id.gt(111)).await?,
                Repo::<Post>::delete_many(every()).await?,
            ])
        });
        assert_eq!(write.await.expect("counts"), [1, 1, 1, 2]);
    }
}

#[tokio::test]
async fn a_row_two_policies_hold_is_inserted_as_each_fills_it_and_met_where_each_reaches_it() {
    for first in 0..2 {
        let lab = Lab::holding(BLOG).await;
        let kept = held_to_both(&lab, org_and_author, first, async {
            // The one gives the org, the other the author.
            let own = new("own").await?;
            assert_eq!((own.org_id, own.author_id), (1, Some(1)));
            let met = new("p110").or_existing(Post::slug).await?;
            assert!(
                matches!(met, Insertion::Existing(Post { id: 110, .. })),
                "{met:?}"
            );
            let changed = new("p110").or_update(Post::slug).await?;
            assert!(
                matches!(changed, Upsertion::Updated(Post { id: 110, .. })),
                "{changed:?}"
            );
            Ok(())
        });
        kept.await.expect("their own");
        for (insert, column) in [
            (new("a").set(Post::org_id, 2), "org_id"),
            (new("b").set(Post::author_id, 3), "author_id"),
            (new("c").set(Post::author_id, None), "author_id"),
        ] {
            refuses(&lab, org_and_author, first, insert, &[column]).await;
        }
        let met = || new("p110").or_update(Post::slug);
        let (org, author) = (met().set(Post::org_id, 2), met().set(Post::author_id, 3));
        refuses(&lab, org_and_author, first, org, &["org_id"]).await;
        refuses(&lab, org_and_author, first, author, &["author_id"]).await;
        // Out of the reach of the one, then of the other.
        for slug in ["p130", "p210"] {
            let met = [
                held_to_both(&lab, org_and_author, first, async {
                    new(slug).or_existing(Post::slug).await.map(drop)
                })
                .await,
                held_to_both(&lab, org_and_author, first, async {
                    new(slug).or_update(Post::slug).await.map(drop)
                })
                .await,
            ];
            for held in met {
                assert!(
                    matches!(held, Err(Failed::Repo(RepoError::UniqueViolation(_)))),
                    "{slug}: {held:?}"
                );
            }
        }
    }
}

/// The one holds a new post to author 1, whom it reads; the other creates posts, and reads the
/// authors where it `reads`.
fn holding_and_creating<const READS: bool>() -> [Ability; 2] {
    [
        ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Author);
            org.can(Create, Post).when(Post::author_id.eq(1));
        }),
        ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Create, Post);
            if READS {
                org.can(Read, Author);
            }
        }),
    ]
}

/// A policy answers for the keys it holds itself, and for those alone.
#[tokio::test]
async fn a_key_one_policy_holds_is_still_asked_of_the_other() {
    let logs = LogCapture::install();
    let lab = Lab::holding(BLOG).await;
    for first in 0..2 {
        // Said, and left to the grant that holds it.
        for own in [|| new("own").set(Post::author_id, 1), || new("own")] {
            let refused = held_to_both(&lab, holding_and_creating::<false>, first, async {
                assert_eq!(unknown(own().await), ["author_id"]);
                Ok(())
            });
            assert!(matches!(refused.await, Err(Failed::Unit(_))));
        }
        let kept = held_to_both(&lab, holding_and_creating::<true>, first, async {
            new(["one", "other"][first]).await
        });
        assert_eq!(kept.await.expect("read by both").author_id, Some(1));
    }
    // The grant that is missing is told each time, beside what asked for it.
    let said = "access denied — a key the write gives points outside the caller's scope";
    let said = logs.find(ORM, said);
    assert_eq!(said.len(), 4);
    for line in said {
        assert_eq!(line.field("points_to").as_deref(), Some("author"));
        let hint = line.field("hint").expect("what to do");
        assert!(hint.contains("`AbilityFactory`"), "{hint}");
    }
}

/// Drafts to leave as they like, under a policy that names two columns, and under one that names two
/// others and bars the posts of author 5.
fn editor_and_columns() -> [Ability; 2] {
    [
        ability(|rules| {
            let mut org = rules.tenant(1);
            org.can(Read, Post);
            org.can(Update, Post)
                .from(Post::status.eq(PostStatus::Draft))
                .fields((Post::status, Post::title));
        }),
        ability(|rules| {
            rules.can(Read, Post);
            rules
                .can(Update, Post)
                .fields((Post::status, Post::slug, Post::author_id));
            rules
                .cannot((Read, Update), Post)
                .when(Post::author_id.eq(5));
        }),
    ]
}

#[tokio::test]
async fn a_column_two_policies_name_is_set_where_each_permits_it_and_a_denial_of_either_holds() {
    let lab = Lab::holding(BLOG).await;
    for first in 0..2 {
        // Each column one of them withholds, in the order the caller set them.
        let set = Repo::<Post>::update(110).set(Post::slug, "own");
        let set = set
            .set(Post::status, PostStatus::Published)
            .set(Post::title, "Own");
        refuses(&lab, editor_and_columns, first, set, &["slug", "title"]).await;

        let read = held_to_both(&lab, editor_and_columns, first, async {
            // 150 is by the author denied, and 100 by none, which the denial compares with a null.
            let posts = ids(&Repo::<Post>::all().await?);
            let publish = |id| Repo::<Post>::update(id).set(Post::status, PostStatus::Published);
            for id in [100, 150, 210] {
                let none = publish(id).await;
                assert!(matches!(none, Err(RepoError::NotFound)), "{id}: {none:?}");
            }
            let id = [110, 130][first];
            assert_eq!(publish(id).await?.id, id);
            // It is a draft no more.
            let again = publish(id).await;
            assert!(matches!(again, Err(RepoError::NotFound)), "{again:?}");
            Ok(posts)
        });
        assert_eq!(read.await.expect("answers"), [110, 120, 130, 140]);
    }
}

#[tokio::test]
async fn a_write_one_policy_grants_nothing_of_leaves_every_row_as_it_was() {
    fn writer_and_reader() -> [Ability; 2] {
        [
            ability(|rules| drop(rules.tenant(1).can(Manage, Post))),
            ability(|rules| drop(rules.can(Read, Post))),
        ]
    }
    let lab = Lab::holding(BLOG).await;
    for first in 0..2 {
        refuses(&lab, writer_and_reader, first, new("own"), &[]).await;
        let written = held_to_both(&lab, writer_and_reader, first, async {
            assert!(Repo::<Post>::find_by_id(110).await?.is_some());
            let own = Repo::<Post>::update(110).set(Post::title, "Own").await;
            let stamped = Repo::<Post>::soft_delete(110).await;
            for none in [own.map(drop), stamped, Repo::<Post>::delete(110).await] {
                assert!(matches!(none, Err(RepoError::NotFound)), "{none:?}");
            }
            let every = || Post::id.gt(0);
            Ok([
                Repo::<Post>::update_many(every())
                    .set(Post::title, "Own")
                    .await?,
                Repo::<Post>::soft_delete_many(every()).await?,
                Repo::<Post>::delete_many(every()).await?,
            ])
        });
        assert_eq!(written.await.expect("counts"), [0, 0, 0]);
    }
}

type Asking = Pin<Box<dyn Future<Output = Result<(), RepoError>> + Send>>;

/// One way of asking for a column, by everyone's rows or by those of [`half_told`], and the columns
/// of it these withhold.
type Way = (
    &'static str,
    fn(everyone: bool) -> Asking,
    &'static [&'static str],
);

/// Every post of the org by three of its columns, and the caller's own whole; two columns of an
/// author, and two of a comment.
fn half_told() -> Ability {
    ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Post)
            .fields((Post::id, Post::title, Post::author_id));
        org.can(Read, Post).when(Post::author_id.eq(1));
        org.can(Read, Author).fields((Author::id, Author::name));
        org.can(Read, Comment).fields((Comment::id, Comment::body));
        org.can(Read, Tag).fields((Tag::id, Tag::author_id));
        org.can(Read, PostTag)
            .fields((PostTag::post_id, PostTag::tag_id));
        org.can(Read, Note).fields((Note::id, Note::post_id));
        org.can(Read, Sheet);
        org.can((Create, Update, Delete), Post)
            .when(Post::author_id.eq(1));
    })
}

/// A comment, whose org its caller may not read.
#[expect(dead_code, reason = "what a statement asks of it is read, never a row")]
#[entity(table = "comment")]
struct Note {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    post_id: i64,
    #[relation(key = post_id, on_delete = cascade)]
    sheet: BelongsTo<Sheet>,
    deleted_at: Option<Timestamp>,
}

/// The post it is on, whose org they read.
#[expect(dead_code, reason = "what a statement asks of it is read, never a row")]
#[entity(table = "post")]
struct Sheet {
    id: i64,
    #[column(tenant)]
    org_id: i64,
    author_id: Option<i64>,
    author: BelongsTo<Author>,
    deleted_at: Option<Timestamp>,
}

/// Written by hand of the row a lock takes, beside another that has the same.
fn of_the_org() -> Condition<Note> {
    condition!("org_id = 1")
}

fn rows<E: Entity>(everyone: bool) -> RepoSelect<E> {
    match everyone {
        true => Repo::unscoped().limit(None),
        false => Repo::scoped(Read),
    }
}

fn sent<T: 'static>(
    statement: impl IntoFuture<Output = Result<T, RepoError>, IntoFuture: Send + 'static>,
) -> Asking {
    let sent = statement.into_future();
    Box::pin(async { sent.await.map(drop) })
}

fn all_of<E: Entity, R: Send + 'static>(select: RepoSelect<E, R>) -> Asking {
    Box::pin(async { select.all().await.map(drop) })
}

fn groups<E: Entity, R: Send + 'static>(groups: RepoGroupBy<E, R>) -> Asking {
    Box::pin(async { groups.all().await.map(drop) })
}

/// `$verb` of `Repo`, asked of everyone's rows where `$everyone` says so.
macro_rules! asked {
    ($everyone:expr, $entity:ty, $verb:ident($($given:expr),*) $($then:tt)*) => {
        match $everyone {
            true => sent(Repo::<$entity>::unscoped().$verb($($given),*) $($then)*),
            false => sent(Repo::<$entity>::$verb($($given),*) $($then)*),
        }
    };
}

/// The post `$slug` inserted by author 1, and what is asked of the one it meets.
macro_rules! met {
    ($everyone:expr, $slug:literal $($then:tt)*) => {
        match $everyone {
            true => {
                let new = NewPost { slug: $slug.into(), title: "New".into() };
                let new = Repo::<Post>::unscoped().insert(new).set(Post::org_id, 1);
                sent(new.set(Post::author_id, 1) $($then)*)
            }
            false => sent(new($slug) $($then)*),
        }
    };
}

/// The same of two posts inserted together.
macro_rules! many_met {
    ($everyone:expr, $($then:tt)*) => {{
        let rows = ["p110", "p119"].map(|slug| NewPost { slug: slug.into(), title: "New".into() });
        match $everyone {
            true => {
                let new = Repo::<Post>::unscoped().insert_many(rows).set(Post::org_id, 1);
                sent(new.set(Post::author_id, 1).$($then)*)
            }
            false => {
                let new = Repo::<Post>::insert_many(rows).set(Post::status, PostStatus::Draft);
                sent(new.$($then)*)
            }
        }
    }};
}

const SLUG: &[&str] = &["slug"];

/// The slug a post is met by, and what its title is then computed from.
const SLUG_AND_STATUS: &[&str] = &["slug", "status"];

fn with_status() -> Expression<Post, String> {
    expression!("{Post::title} || {Post::status}::text" as String)
}

fn by_slug() -> Condition<Post> {
    Post::slug.starts_with("p")
}

fn upper() -> Expression<Post, String> {
    expression!("upper({Post::slug})" as String)
}

const WAYS: &[Way] = &[
    (
        "a filter",
        |every| all_of(rows(every).filter(by_slug())),
        SLUG,
    ),
    (
        "a filter beside others",
        |every| all_of(rows(every).filter(!(Post::id.eq(1) & (Post::title.eq("a") | by_slug())))),
        SLUG,
    ),
    (
        "an order",
        |every| all_of(rows(every).order_by(Post::slug.asc())),
        SLUG,
    ),
    (
        "a computed order",
        |every| all_of(rows(every).order_by(upper().desc())),
        SLUG,
    ),
    (
        "a text",
        |every| all_of(rows::<Post>(every).filter(condition!("lower(Slug) = 'p1'"))),
        SLUG,
    ),
    (
        "a quoted text",
        |every| {
            all_of(rows::<Post>(every).order_by(expression!("\"slug\" || 'a'" as String).asc()))
        },
        SLUG,
    ),
    (
        "a text on a row it points to",
        |every| all_of(rows(every).filter(Post::author.has(condition!("slug = 'p1'")))),
        SLUG,
    ),
    (
        "a text on everyone's rows in a select",
        |every| {
            let named = Repo::<Author>::unscoped().filter(condition!("slug = 'p1'"));
            all_of(rows(every).filter(Post::author_id.is_in(named.select(Author::id))))
        },
        SLUG,
    ),
    (
        "chosen values",
        |every| all_of(rows::<Post>(every).select((Post::id, Post::slug))),
        SLUG,
    ),
    (
        "a value beside a row",
        |every| all_of(rows::<Post>(every).with(upper())),
        SLUG,
    ),
    (
        "a value beside a row of a relation",
        |every| all_of(rows::<Author>(every).with(Author::posts.with(upper()))),
        SLUG,
    ),
    (
        "how many of some a relation reaches",
        |every| all_of(rows::<Author>(every).with(Author::posts.filter(by_slug()).count())),
        SLUG,
    ),
    (
        "how many of the first of them",
        |every| {
            let first = Author::posts.order_by(Post::slug.asc()).limit(1);
            all_of(rows::<Author>(every).with(first.count()))
        },
        SLUG,
    ),
    (
        "what a relation adds up to",
        |every| all_of(rows::<Author>(every).select(Author::posts.aggregate(Post::slug.max()))),
        SLUG,
    ),
    (
        "a text of a relation",
        |every| {
            let last = expression!("max(slug)" as Option<String>);
            all_of(rows::<Author>(every).with(Author::posts.aggregate(last)))
        },
        SLUG,
    ),
    (
        "a filter by a value of the one",
        |every| all_of(rows(every).filter(Author::latest_post.select(Post::slug).eq("p1"))),
        SLUG,
    ),
    (
        "an order by a value of the one",
        |every| {
            let slug = Author::latest_post.select(Post::slug);
            all_of(rows::<Author>(every).order_by(slug.asc().nulls_last()))
        },
        SLUG,
    ),
    (
        "a value of the one of one beside",
        |every| {
            let slug = Author::latest_post.select(Post::slug);
            all_of(rows::<Post>(every).with(Post::author.with(slug)))
        },
        SLUG,
    ),
    (
        "whether each meets a condition",
        |every| all_of(rows::<Post>(every).with(by_slug())),
        SLUG,
    ),
    (
        "an order by a condition",
        |every| all_of(rows(every).order_by(by_slug().desc())),
        SLUG,
    ),
    (
        "groups by a condition",
        |every| groups(rows::<Post>(every).group_by(by_slug())),
        SLUG,
    ),
    (
        "whether a relation reaches one of some",
        |every| all_of(rows::<Author>(every).with(Author::posts.filter(by_slug()).exists())),
        SLUG,
    ),
    (
        "a value of the one of a select",
        |every| {
            let slugs = rows::<Author>(every).select(Author::latest_post.select(Post::slug));
            all_of(rows(every).filter(Post::title.is_in(slugs)))
        },
        SLUG,
    ),
    (
        "the column a relation goes by",
        |every| groups(rows::<Post>(every).group_by(Post::comments.count())),
        &["post_id"],
    ),
    (
        "what is added up of a relation",
        |every| sent(rows::<Post>(every).aggregate(Post::comments.count().sum())),
        &["post_id"],
    ),
    (
        "what an update computes from a relation",
        |every| {
            let banned = Post::author.select(Author::banned);
            let banned = expression!("coalesce({banned}::text, 'none')" as String);
            asked!(every, Post, update(110).set(Post::title, banned))
        },
        &["banned"],
    ),
    (
        "what an update of many finds by a relation",
        |every| {
            let few = Post::comments.count().lt(2);
            asked!(every, Post, update_many(few).set(Post::title, "New"))
        },
        &["post_id"],
    ),
    (
        "the rows of a walk",
        |every| sent(async move { rows(every).filter(by_slug()).chunks(2).next().await }),
        SLUG,
    ),
    (
        "what a walk answers",
        |every| sent(async move { rows::<Post>(every).select(upper()).chunks(2).next().await }),
        SLUG,
    ),
    (
        "the rows locked",
        |every| sent(rows(every).filter(by_slug()).for_update().all()),
        SLUG,
    ),
    (
        "the order they are locked in",
        |every| sent(rows(every).order_by(upper().asc()).for_share().one()),
        SLUG,
    ),
    (
        "what is answered of one locked",
        |every| {
            let named = rows::<Post>(every).select(Post::slug);
            sent(named.for_update().skip_locked().find_by_id(110))
        },
        SLUG,
    ),
    (
        "what a locked row is beside",
        |every| {
            let named = Author::posts.filter(by_slug());
            sent(rows::<Author>(every).with(named).for_update().all())
        },
        SLUG,
    ),
    (
        "a text on a row locked",
        |every| {
            let notes = rows(every).with(Note::sheet).filter(of_the_org());
            sent(notes.for_update().all())
        },
        &["org_id"],
    ),
    (
        "a text on a row shared",
        |every| {
            let notes = rows(every).filter(of_the_org()).with(Note::sheet);
            sent(notes.for_share().find_by_id(1))
        },
        &["org_id"],
    ),
    (
        "a text on a row locked, of which a value is answered",
        |every| {
            let notes = rows::<Note>(every).select(Note::id).with(Note::sheet);
            sent(notes.filter(of_the_org()).for_update().all())
        },
        &["org_id"],
    ),
    (
        "a text in the order rows are locked in",
        |every| {
            let by = expression!("org_id + 1" as i64);
            let notes = rows::<Note>(every).with(Note::sheet).order_by(by.asc());
            sent(notes.for_update().all())
        },
        &["org_id"],
    ),
    (
        "a text on a row locked, beside a relation of a relation",
        |every| {
            let sheet = Note::sheet.with(Sheet::author);
            sent(
                rows(every)
                    .with(sheet)
                    .filter(of_the_org())
                    .for_update()
                    .all(),
            )
        },
        // The note's, and that of the author of its post.
        &["org_id", "org_id"],
    ),
    (
        "what is counted",
        |every| sent(rows(every).filter(by_slug()).count()),
        SLUG,
    ),
    (
        "whether there is one",
        |every| sent(rows(every).filter(by_slug()).exists()),
        SLUG,
    ),
    (
        "an aggregate",
        |every| sent(rows::<Post>(every).aggregate((Post::id.count(), Post::slug.max()))),
        SLUG,
    ),
    (
        "the order of the rows it is of",
        |every| {
            let last = rows(every).order_by(Post::slug.desc()).limit(3);
            sent(last.aggregate(Post::id.sum()))
        },
        SLUG,
    ),
    (
        "both",
        |every| {
            let drafts = rows(every).filter(Post::status.eq(PostStatus::Draft));
            sent(drafts.aggregate(Post::slug.min()))
        },
        &["status", "slug"],
    ),
    (
        "a key of a group",
        |every| groups(rows(every).group_by((Post::title, Post::slug))),
        SLUG,
    ),
    (
        "what a group adds up to",
        |every| groups(rows(every).group_by(Post::title).with(Post::slug.max())),
        SLUG,
    ),
    (
        "which groups",
        |every| {
            groups(
                rows(every)
                    .group_by(Post::title)
                    .having(Post::slug.max().gt("a")),
            )
        },
        SLUG,
    ),
    (
        "the order of groups",
        |every| {
            groups(
                rows(every)
                    .group_by(Post::title)
                    .order_by(Post::slug.max().asc()),
            )
        },
        SLUG,
    ),
    (
        "the rows of a group",
        |every| {
            let first = rows::<Post>(every).order_by(Post::slug.asc()).limit(2);
            groups(first.group_by(Post::title))
        },
        SLUG,
    ),
    (
        "a relation's filter",
        |every| all_of(rows::<Author>(every).filter(Author::latest_post.has(by_slug()))),
        SLUG,
    ),
    (
        "the order of what is linked",
        |every| all_of(rows::<Post>(every).with(Post::tags)),
        &["position"],
    ),
    (
        "which links, and the order of the rows they reach",
        |every| all_of(rows::<Post>(every).with(Post::pinned_tags)),
        &["pinned", "name"],
    ),
    (
        "what is linked to one",
        |every| all_of(rows::<Tag>(every).of(Post::tags, 110)),
        &["position"],
    ),
    (
        "what a row linked holds",
        |every| all_of(rows::<Post>(every).filter(Post::tags.has(Tag::name.eq("a")))),
        &["name"],
    ),
    (
        "what a link holds",
        |every| all_of(rows::<Post>(every).filter(Post::tags.has(PostTag::pinned.eq(true)))),
        &["pinned"],
    ),
    (
        "what links add up to",
        |every| all_of(rows::<Post>(every).with(Post::tags.aggregate(PostTag::position.max()))),
        &["position"],
    ),
    (
        "what the rows linked add up to",
        |every| {
            all_of(
                rows::<Post>(every)
                    .with(Post::tags.aggregate(PostTag::tag.select(Tag::name).max())),
            )
        },
        &["name"],
    ),
    (
        "a relation there is",
        |every| {
            let named = Author::posts.filter(by_slug()).exists();
            all_of(rows::<Author>(every).filter(!named))
        },
        SLUG,
    ),
    (
        "a relation's order",
        |every| {
            let first = Author::posts.order_by(upper().asc()).limit(1);
            all_of(rows::<Author>(every).with(first))
        },
        SLUG,
    ),
    (
        "what a relation declares",
        |every| all_of(rows::<Author>(every).with(Author::published_posts)),
        &["status"],
    ),
    (
        "a relation of a relation",
        |every| {
            let named = Post::author.with(Author::posts.filter(by_slug()));
            all_of(rows(every).with(named))
        },
        SLUG,
    ),
    (
        "the column a relation goes by",
        |every| all_of(rows::<Comment>(every).with(Comment::post)),
        &["post_id"],
    ),
    (
        "the one it goes by there",
        |every| all_of(rows(every).filter(Post::comments.exists())),
        &["post_id"],
    ),
    (
        "a relation from a row",
        |every| {
            let of = Author::posts.filter(by_slug());
            all_of(rows::<Post>(every).of(of, 1))
        },
        SLUG,
    ),
    (
        "the one a row reaches by",
        |every| all_of(rows::<Comment>(every).of(Post::comments, 110)),
        &["post_id"],
    ),
    (
        "a relation loaded",
        |every| {
            let author = Author {
                id: 1,
                org_id: 1,
                name: "ada".into(),
                banned: false,
                deleted_at: None,
            };
            asked!(every, Author, load(author, Author::posts.filter(by_slug())))
        },
        SLUG,
    ),
    (
        "every one of them",
        |every| {
            let of_ada = Comment::post.has(by_slug() & Post::author.has(Author::banned.eq(false)));
            all_of(rows::<Comment>(every).filter(of_ada))
        },
        &["post_id", "slug", "banned"],
    ),
    (
        "what a select in a condition finds",
        |every| {
            let named = rows(every).filter(by_slug()).select(Post::id);
            all_of(rows::<Comment>(every).filter(Comment::id.is_in(named)))
        },
        SLUG,
    ),
    (
        "what a select in a condition answers",
        |every| {
            let slugs = rows::<Post>(every).select(Post::slug);
            all_of(rows::<Author>(every).filter(Author::name.not_in(slugs)))
        },
        SLUG,
    ),
    (
        "what is compared with a select",
        |every| {
            let names = rows::<Author>(every).select(Author::name);
            all_of(rows::<Post>(every).filter(Post::slug.is_in(names)))
        },
        SLUG,
    ),
    (
        "the order of a select in a condition",
        |every| {
            let last = rows::<Post>(every).order_by(Post::slug.desc()).limit(3);
            all_of(rows::<Author>(every).filter(Author::id.is_in(last.select(Post::author_id))))
        },
        SLUG,
    ),
    (
        "the groups of a select in a condition",
        |every| {
            let groups = rows::<Post>(every).group_by(Post::author_id);
            let groups = groups.having(Post::slug.max().gt("a"));
            all_of(rows::<Author>(every).filter(Author::id.is_in(groups)))
        },
        SLUG,
    ),
    (
        "a value of a select",
        |every| {
            let last = rows::<Post>(every).aggregate(Post::slug.max());
            all_of(rows::<Author>(every).filter(Author::name.gt(last)))
        },
        SLUG,
    ),
    (
        "a select of a select",
        |every| {
            let named = rows(every).filter(by_slug()).select(Post::id);
            let said = rows::<Comment>(every).filter(Comment::id.is_in(named));
            all_of(rows::<Author>(every).filter(Author::id.is_in(said.select(Comment::id))))
        },
        SLUG,
    ),
    (
        "a select a relation asks",
        |every| {
            let named = rows(every).filter(by_slug()).select(Post::id);
            all_of(rows::<Author>(every).with(Author::posts.filter(Post::id.is_in(named))))
        },
        SLUG,
    ),
    (
        "which groups, by a select",
        |every| {
            let last = rows::<Post>(every).aggregate(Post::slug.max());
            groups(
                rows(every)
                    .group_by(Post::title)
                    .having(Post::title.max().lt(last)),
            )
        },
        SLUG,
    ),
    (
        "what an update sets by a select",
        |every| {
            let banned = rows::<Author>(every).filter(Author::banned.eq(true));
            asked!(
                every,
                Post,
                update(110).set(Post::author_id, banned.aggregate(Author::id.max()))
            )
        },
        &["banned"],
    ),
    (
        "what an update of many finds by a select",
        |every| {
            let named = rows::<Post>(every).select(Post::slug);
            asked!(
                every,
                Post,
                update_many(Post::title.is_in(named)).set(Post::title, "a")
            )
        },
        SLUG,
    ),
    (
        "what an erasure finds by a select",
        |every| {
            let named = rows::<Post>(every).select(Post::slug);
            asked!(every, Post, delete_many(Post::title.is_in(named)))
        },
        SLUG,
    ),
    (
        "what an insert sets by a select",
        |every| {
            let banned = rows::<Author>(every).filter(Author::banned.eq(true));
            met!(
                every,
                "sel".set(Post::author_id, banned.aggregate(Author::id.max()))
            )
        },
        &["banned"],
    ),
    (
        "what an update finds",
        |every| asked!(every, Post, update_many(by_slug()).set(Post::title, "a")),
        SLUG,
    ),
    (
        "the order it finds them in",
        |every| {
            let by = Post::slug.asc();
            asked!(
                every,
                Post,
                update_many(Post::id.eq(110))
                    .set(Post::title, "a")
                    .order_by(by)
                    .limit(1)
            )
        },
        SLUG,
    ),
    (
        "what an update computes from",
        |every| asked!(every, Post, update(110).set(Post::title, upper())),
        SLUG,
    ),
    (
        "what an update of many computes from",
        |every| {
            asked!(
                every,
                Post,
                update_many(Post::id.eq(110)).set(Post::title, upper())
            )
        },
        SLUG,
    ),
    (
        "what a soft delete finds",
        |every| asked!(every, Post, soft_delete_many(Post::slug.eq("p"))),
        SLUG,
    ),
    (
        "what a restore finds",
        |every| asked!(every, Post, restore_many(Post::slug.eq("p"))),
        SLUG,
    ),
    (
        "what an erasure finds",
        |every| asked!(every, Post, delete_many(Post::slug.eq("p"))),
        SLUG,
    ),
    (
        "the key of a row met",
        |every| met!(every, "p110".or_existing(Post::slug)),
        SLUG,
    ),
    (
        "the key of a row updated",
        |every| met!(every, "p110".or_update(Post::slug)),
        SLUG,
    ),
    (
        "the key of a row updated as said",
        |every| met!(every, "p110".or_update(Post::slug).set(Post::title, "a")),
        SLUG,
    ),
    (
        "what a row met becomes",
        |every| {
            met!(
                every,
                "p110".or_update(Post::slug).set(Post::title, with_status())
            )
        },
        SLUG_AND_STATUS,
    ),
    (
        "the key of many rows met",
        |every| many_met!(every, or_existing(Post::slug)),
        SLUG,
    ),
    (
        "the key of many rows updated",
        |every| many_met!(every, or_update(Post::slug)),
        SLUG,
    ),
    (
        "what many rows met become",
        |every| many_met!(every, or_update(Post::slug).set(Post::title, with_status())),
        SLUG_AND_STATUS,
    ),
];

/// What fails on the post 151, which is deleted, and is less than nothing of those before it.
fn past_the_last() -> Expression<Post, i64> {
    expression!("1000 / ({Post::id} - 151)" as i64)
}

fn before_the_last() -> Condition<Post> {
    past_the_last().lt(0)
}

/// What is asked, by what it is said, of everyone's rows where it is told so.
type Ask = (&'static str, fn(everyone: bool) -> Asking);

/// Each way a statement asks for the rows that meet a condition some may fail.
const ASKED_OF_LIVE_ROWS: &[Ask] = &[
    ("a filter", |every| {
        all_of(rows(every).filter(before_the_last()))
    }),
    ("a filter negated", |every| {
        all_of(rows(every).filter(!(before_the_last() | Post::id.eq(110))))
    }),
    ("an order", |every| {
        all_of(
            rows(every)
                .filter(before_the_last())
                .order_by(past_the_last().asc()),
        )
    }),
    ("a value", |every| {
        all_of(
            rows(every)
                .filter(before_the_last())
                .select(past_the_last()),
        )
    }),
    ("a value beside a row", |every| {
        all_of(rows(every).filter(before_the_last()).with(past_the_last()))
    }),
    ("how many", |every| {
        sent(rows(every).filter(before_the_last()).count())
    }),
    ("whether there is one", |every| {
        sent(rows(every).filter(before_the_last()).exists())
    }),
    ("an aggregate", |every| {
        let rows = rows(every).filter(before_the_last());
        sent(rows.aggregate(past_the_last().sum()))
    }),
    ("a group", |every| {
        let rows = rows(every).filter(before_the_last());
        groups(rows.group_by(past_the_last()))
    }),
    ("a piece of a walk", |every| {
        let rows = rows(every).filter(before_the_last());
        sent(async move { rows.chunks(2).next().await })
    }),
    ("the rows locked", |every| {
        sent(rows(every).filter(before_the_last()).for_update().all())
    }),
    ("a relation there is", |every| {
        all_of(rows::<Author>(every).filter(Author::posts.has(before_the_last())))
    }),
    ("a relation beside", |every| {
        all_of(rows::<Author>(every).with(Author::posts.filter(before_the_last())))
    }),
    ("a condition as a value", |every| {
        let rows = rows(every).order_by(before_the_last().desc());
        all_of(rows.with(before_the_last()))
    }),
    ("groups by a condition", |every| {
        groups(rows(every).group_by(before_the_last()))
    }),
    ("whether a relation reaches one", |every| {
        let light = || Author::posts.has(before_the_last());
        all_of(rows::<Author>(every).order_by(light().asc()).with(light()))
    }),
    ("how many a relation reaches", |every| {
        let light = || Author::posts.filter(before_the_last()).count();
        let authors = rows::<Author>(every).filter(light().gte(0));
        all_of(authors.order_by(light().desc()).with(light()))
    }),
    ("what a relation adds up to", |every| {
        let most = || Author::posts.aggregate(past_the_last().max());
        let authors = rows::<Author>(every).filter(most().is_null() | most().lt(0));
        all_of(authors.order_by(most().asc().nulls_last()).select(most()))
    }),
    ("what a page of a relation adds up to", |every| {
        let page = Author::posts.order_by(past_the_last().asc()).limit(2);
        all_of(rows::<Author>(every).with(page.aggregate(past_the_last().sum())))
    }),
    ("a value of the one", |every| {
        let last = || Author::latest_post.select(past_the_last());
        let authors = rows::<Author>(every).filter(last().is_distinct_from(7));
        all_of(authors.order_by(last().asc().nulls_last()).with(last()))
    }),
    ("groups by what a relation adds up to", |every| {
        let most = Author::posts.aggregate(past_the_last().max());
        groups(rows::<Author>(every).group_by(most))
    }),
    ("the most a relation adds up to", |every| {
        let most = Author::posts.aggregate(past_the_last().max());
        sent(rows::<Author>(every).aggregate(most.max()))
    }),
    ("an update by a relation", |every| {
        let light = Author::posts.filter(before_the_last()).count();
        let named = expression!("{light}::text" as String);
        let light = Author::posts.filter(before_the_last()).count();
        asked!(
            every,
            Author,
            update_many(light.gte(0)).set(Author::name, named)
        )
    }),
    ("a relation from a row", |every| {
        all_of(rows::<Post>(every).of(Author::posts.filter(before_the_last()), 5))
    }),
    ("an update of many", |every| {
        asked!(
            every,
            Post,
            update_many(before_the_last()).set(Post::title, "New")
        )
    }),
    ("an update of the first", |every| {
        let first = Post::id.asc();
        asked!(
            every,
            Post,
            update_many(before_the_last())
                .set(Post::title, "New")
                .order_by(first)
                .limit(1)
        )
    }),
    ("a soft delete of many", |every| {
        asked!(every, Post, soft_delete_many(before_the_last()))
    }),
    ("a select in a filter", |every| {
        all_of(rows(every).filter(Comment::post_id.is_in(ids_before_the_last(every))))
    }),
    ("a select none is in", |every| {
        all_of(rows(every).filter(Comment::pinned_by.not_in(ids_before_the_last(every))))
    }),
    ("a value in a filter", |every| {
        let last = rows(every).filter(before_the_last());
        let last = last.aggregate(Post::id.max());
        all_of(rows(every).filter(Comment::post_id.eq(last)))
    }),
    ("a select beside a lock", |every| {
        let asked = Comment::pinned_by.is_in(ids_before_the_last(every));
        sent(rows(every).filter(asked).for_update().all())
    }),
    ("a select in an update", |every| {
        let asked = Comment::post_id.is_in(ids_before_the_last(every));
        asked!(every, Comment, update_many(asked).set(Comment::body, "New"))
    }),
    ("a side of a union", |every| {
        let side = || rows(every).filter(before_the_last());
        let both = side().union_all(side()).order_by(Post::id.asc());
        sent(both.limit(3).all())
    }),
];

fn ids_before_the_last(everyone: bool) -> RepoSelect<Post, i64> {
    rows(everyone).filter(before_the_last()).select(Post::id)
}

/// The server asks an index's own expression of each row of a page it was too coarse to tell apart,
/// before it asks whether the row is one the index is of (`.claude/upstream/postgresql.md`).
#[tokio::test]
async fn a_deleted_row_fails_nothing_asked_of_the_live_ones() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "DROP INDEX post_slug;
         CREATE INDEX ON post USING brin ((1000 / (id - 151))) WHERE deleted_at IS NULL;
         ANALYZE post",
    )
    .await;
    for plan in ["enable_seqscan = off", "enable_indexscan = off"] {
        set(&mut lab, plan).await;
    }
    let everything = || {
        For::Caller(ability(|rules| {
            rules.can(Manage, (Author, Post, Comment));
        }))
    };
    // What a rule asks by a relation or a select is asked of the live rows too, whosever they are.
    let ruled = || {
        For::Caller(ability(|rules| {
            let posted = Author::posts.has(before_the_last());
            rules.can(Read, Author).when(posted);
            let posts = Repo::<Post>::unscoped().filter(before_the_last());
            let posted = Author::id.is_in(posts.select(Post::author_id));
            rules.can(Update, Author).from(posted);
        }))
    };
    let mut failed = Vec::new();
    for plan in PLANS {
        set(&mut lab, plan).await;
        for (said, asks) in ASKED_OF_LIVE_ROWS {
            for (who, everyone) in [(everything(), false), (For::Job, true)] {
                let asked = unit(lab.pool(), who, async move {
                    asks(everyone).await?;
                    // Nothing is kept: the next one asks for the same rows.
                    Err::<(), _>(RepoError::NotFound)
                });
                match asked.await {
                    Err(Failed::Repo(RepoError::NotFound)) => {}
                    met => failed.push(format!("{plan}: {said}, everyone {everyone}: {met:?}")),
                }
            }
        }
        let ruled = unit(lab.pool(), ruled(), async {
            let read = Repo::<Author>::scoped(Read).count().await?;
            let every = Repo::<Author>::update_many(Author::id.gt(0));
            Ok((read, every.set(Author::name, "New").await?))
        });
        match ruled.await {
            Ok((read, wrote)) if read > 0 && wrote == read => {}
            met => failed.push(format!("{plan}: a rule: {met:?}")),
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A port no server listens on: what is refused there was never sent.
fn nowhere() -> DatabasePool {
    let config = DatabaseConfig {
        url: "postgres://app@127.0.0.1:1/app?sslmode=disable".into(),
        ..Default::default()
    };
    DatabasePool::new(&config).expect("a URL it takes")
}

#[tokio::test]
async fn a_column_a_grant_leaves_out_is_asked_for_by_no_statement() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    for (said, asks, withheld) in WAYS {
        let asked = unit(nowhere(), For::Caller(half_told()), asks(false)).await;
        let Err(Failed::Repo(refused)) = asked else {
            panic!("{said}: {asked:?}");
        };
        assert_eq!(forbidden::<()>(Err(refused)), *withheld, "{said}");
        let every = unit(lab.pool(), For::Job, asks(true)).await;
        assert!(every.is_ok(), "{said}: {every:?}");
    }
}

/// What everyone's rows ask of a caller's: what that caller is refused is refused there too.
#[tokio::test]
async fn a_statement_of_everyones_rows_asks_a_caller_only_what_they_may_ask() {
    type Last = nest_rs_orm::__private::RepoAggregate<Option<String>>;
    type OfOther = fn(RepoSelect<Post, String>, Last) -> Asking;
    let last = || Repo::<Post>::scoped(Read).aggregate(Post::slug.max());
    let slugs = || Repo::<Post>::scoped(Read).select(Post::slug);
    let ways: Vec<(&str, OfOther)> = vec![
        ("a filter", |slugs, _| {
            all_of(rows::<Author>(true).filter(Author::name.is_in(slugs)))
        }),
        ("a value", |_, last| {
            all_of(rows::<Author>(true).filter(Author::name.eq(last)))
        }),
        ("an update", |_, last| {
            let last = expression!("coalesce({last}, 'none')" as String);
            sent(Repo::<Post>::unscoped().update(110).set(Post::title, last))
        }),
        ("an update of many", |slugs, _| {
            sent(
                Repo::<Post>::unscoped()
                    .update_many(Post::title.is_in(slugs))
                    .set(Post::title, "a"),
            )
        }),
        ("a soft delete", |slugs, _| {
            sent(Repo::<Post>::unscoped().soft_delete_many(Post::title.is_in(slugs)))
        }),
        ("an erasure", |slugs, _| {
            sent(Repo::<Post>::unscoped().delete_many(Post::title.is_in(slugs)))
        }),
        ("an insert", |_, last| {
            let new = NewPost {
                slug: "sel".into(),
                title: "New".into(),
            };
            let new = Repo::<Post>::unscoped().insert(new).set(Post::org_id, 1);
            let last = expression!("coalesce({last}, 'none')" as String);
            sent(new.set(Post::author_id, 1).set(Post::title, last))
        }),
        ("an upsert", |_, last| {
            let new = NewPost {
                slug: "sel".into(),
                title: "New".into(),
            };
            let new = Repo::<Post>::unscoped().insert(new).set(Post::org_id, 1);
            let last = expression!("coalesce({last}, 'none')" as String);
            sent(
                new.set(Post::author_id, 1)
                    .or_update(Post::slug)
                    .set(Post::title, last),
            )
        }),
        ("an insert of many", |_, last| {
            let new = |slug: &str| NewPost {
                slug: slug.into(),
                title: "New".into(),
            };
            let new = Repo::<Post>::unscoped().insert_many([new("sel"), new("sem")]);
            let last = expression!("coalesce({last}, 'none')" as String);
            sent(
                new.set(Post::org_id, 1)
                    .set(Post::author_id, 1)
                    .set(Post::title, last),
            )
        }),
        ("an upsert of many", |_, last| {
            let new = |slug: &str| NewPost {
                slug: slug.into(),
                title: "New".into(),
            };
            let new = Repo::<Post>::unscoped().insert_many([new("sel"), new("sem")]);
            let new = new.set(Post::org_id, 1).set(Post::author_id, 1);
            let last = expression!("coalesce({last}, 'none')" as String);
            sent(new.or_update(Post::slug).set(Post::title, last))
        }),
        ("a relation loaded", |slugs, _| {
            let author = Author {
                id: 1,
                org_id: 1,
                name: "ada".into(),
                banned: false,
                deleted_at: None,
            };
            sent(
                Repo::<Author>::unscoped()
                    .load(author, Author::posts.filter(Post::title.is_in(slugs))),
            )
        }),
    ];
    for (said, way) in &ways {
        let asked = unit(nowhere(), For::Caller(half_told()), way(slugs(), last())).await;
        let Err(Failed::Repo(refused)) = asked else {
            panic!("{said}: {asked:?}");
        };
        assert_eq!(forbidden::<()>(Err(refused)), ["slug"], "{said}");
        let job = unit(nowhere(), For::Job, way(slugs(), last())).await;
        let job = format!("{job:?}");
        assert!(job.contains("a job works for no one"), "{said}: {job}");
    }
    // One that asks no column says whose it is all the same.
    let counted = async {
        let many = Repo::<Post>::scoped(Read).count();
        Repo::<Author>::unscoped()
            .filter(Author::id.lt(many))
            .all()
            .await
            .map(drop)
    };
    let job = format!("{:?}", unit(nowhere(), For::Job, counted).await);
    assert!(job.contains("a job works for no one"), "{job}");
    // One no guard gave an ability reads none.
    let lab = Lab::holding(BLOG).await;
    let none = unit(lab.pool(), For::Nobody, async {
        let every = || Repo::<Post>::unscoped().limit(None);
        let own = || Repo::<Author>::scoped(Read).select(Author::id);
        let one = every().filter(Post::author_id.is_in(own())).count().await?;
        let other = every()
            .filter(Post::author_id.not_in(own()))
            .count()
            .await?;
        Ok((one, other, every().count().await?))
    });
    let (one, other, every) = none.await.expect("answers");
    assert_eq!((one, other), (0, every));
}

/// One who may do all to the posts of org 1 that meet `when`.
fn opened(when: Condition<Post>) -> Ability {
    ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Author);
        org.can(Manage, Post).when(when);
    })
}

/// One who may do all to the posts of org 1 but those that meet `when`.
fn barred(when: Condition<Post>) -> Ability {
    ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Author);
        org.can(Manage, Post);
        org.cannot(Manage, Post).when(when);
    })
}

fn votes() -> RepoSelect<Vote> {
    Repo::<Vote>::unscoped().limit(None)
}

fn banned_ones() -> RepoSelect<Author, i64> {
    let banned = Repo::<Author>::unscoped().filter(Author::banned.eq(true));
    banned.select(Author::id)
}

/// What a policy asks a select to say, and the posts it leaves, before a soft delete of every row it
/// asks and after.
type Policy = (fn() -> Ability, &'static [i64], &'static [i64]);

#[tokio::test]
async fn a_rule_asks_a_select_of_everyones_rows() {
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(
        "INSERT INTO vote (post_id, author_id) VALUES (110, 1), (110, 5), (120, 1), (150, 2)",
    )
    .await;
    let read = async |rules: Ability, locked: bool| {
        let read = Repo::<Post>::scoped(Read).order_by(Post::id.asc());
        let read = read.select(Post::id);
        let read = unit(lab.pool(), For::Caller(rules), async {
            match locked {
                true => read.for_update().all().await,
                false => read.all().await,
            }
        });
        read.await.map_err(|failed| format!("{failed:?}"))
    };
    let policies: [Policy; 5] = [
        (
            || {
                let voters = votes().filter(Vote::post_id.eq(110));
                opened(Post::author_id.is_in(voters.select(Vote::author_id)))
            },
            &[110, 150],
            &[],
        ),
        // 100 is by none, which a denial compares with a null.
        (
            || barred(Post::author_id.is_in(banned_ones())),
            &[110, 120, 130, 140],
            &[110, 120, 130, 140],
        ),
        (
            || opened(Post::author_id.is_null() | Post::author_id.not_in(banned_ones())),
            &[100, 110, 120, 130, 140],
            &[100, 110, 120, 130, 140],
        ),
        (
            || barred(Post::id.is_in(votes().filter(Vote::author_id.eq(1)).select(Vote::post_id))),
            &[100, 130, 140, 150],
            &[100, 130, 140, 150],
        ),
        // The deleted ones bar through a select of a select too.
        (
            || {
                let voters = Author::id.is_in(votes().select(Vote::author_id));
                let voters = Repo::<Author>::unscoped().filter(voters);
                barred(Post::author_id.is_in(voters.select(Author::id)))
            },
            &[130, 140],
            &[130, 140],
        ),
    ];
    for (place, (policy, before, _)) in policies.iter().enumerate() {
        for locked in [false, true] {
            let read = read(policy(), locked).await;
            assert_eq!(read.as_deref(), Ok(*before), "{place}, locked: {locked}");
        }
    }
    let lifted = "a rule asks no select that counts its rows off, or adds them up";
    let of_everyones = "write `Repo::<Member>::unscoped()`";
    let own = || Repo::<Vote>::scoped(Read);
    // Whichever way it stands: a count that opens where few are found is a bar.
    let few = |most: i64| {
        let strikes = votes().filter(Vote::author_id.eq(5)).count();
        expression!("{strikes}" as i64).lt(most)
    };
    let unvoted = || {
        let voted = votes().exists();
        condition!("NOT {voted}")
    };
    let counted: [&dyn Fn() -> Condition<Post>; 7] = [
        &|| Post::id.is_in(votes().group_by(Vote::post_id)),
        &|| Post::id.is_in(votes().limit(1).select(Vote::post_id)),
        &|| Post::id.is_in(votes().offset(1).select(Vote::post_id)),
        &|| Post::id.eq(votes().aggregate(Vote::post_id.max())),
        &|| few(1),
        &unvoted,
        &|| Post::author.has(Author::id.is_in(votes().limit(1).select(Vote::author_id))),
    ];
    for (place, asked) in counted.iter().enumerate() {
        for policy in [opened(asked()), opened(!asked()), barred(asked())] {
            let refused = read(policy, false).await.expect_err("a refusal");
            assert!(refused.contains(lifted), "{place}: {refused}");
        }
    }
    let refused = [
        (
            opened(Post::id.is_in(own().select(Vote::post_id))),
            of_everyones,
        ),
        (
            opened({
                let voters = Author::id.is_in(own().select(Vote::author_id));
                let voters = Repo::<Author>::unscoped().filter(voters);
                Post::author_id.is_in(voters.select(Author::id))
            }),
            of_everyones,
        ),
    ];
    for (place, (policy, why)) in refused.into_iter().enumerate() {
        let refused = read(policy, false).await.expect_err("a refusal");
        assert!(refused.contains(why), "{place}: {refused}");
    }
    let mut deleting = lab.session().await;
    let deletes = "UPDATE vote SET deleted_at = now(); UPDATE author SET deleted_at = now()";
    crate::lab::run(&mut deleting, deletes).await;
    for (place, (policy, _, after)) in policies.iter().enumerate() {
        for locked in [false, true] {
            let read = read(policy(), locked).await;
            assert_eq!(
                read.as_deref(),
                Ok(*after),
                "{place}, deleted, locked: {locked}"
            );
        }
    }
}

/// The author of 150, found from it: `mal`, 5.
fn its_author() -> RepoSelect<Author, i64> {
    let of = Repo::<Author>::unscoped().of(Post::author, 150);
    of.select(Author::id)
}

/// A rule asks what a relation reaches from one row by `.of(..)` as by `has`: deleting that row, or one
/// it reaches, opens nothing and lifts nothing.
#[tokio::test]
async fn deleting_what_a_rule_reaches_from_one_row_opens_nothing_and_lifts_nothing() {
    let policies: [Policy; 4] = [
        (
            || barred(Post::author_id.is_in(its_author())),
            &[110, 120, 130, 140],
            &[110, 120, 130, 140],
        ),
        (
            || opened(Post::author_id.is_null() | Post::author_id.not_in(its_author())),
            &[100, 110, 120, 130, 140],
            &[100, 110, 120, 130, 140],
        ),
        (|| opened(Post::author_id.is_in(its_author())), &[150], &[]),
        (
            || {
                let his = Repo::<Post>::unscoped().of(Author::posts, 5);
                opened(Post::id.is_in(his.select(Post::id)))
            },
            &[150],
            &[],
        ),
    ];
    for (place, (policy, before, after)) in policies.into_iter().enumerate() {
        let mut lab = Lab::holding(BLOG).await;
        for (left, deletes) in [
            (before, "UPDATE post SET deleted_at = now() WHERE id = 150"),
            (after, "UPDATE author SET deleted_at = now()"),
            (after, "SELECT 1"),
        ] {
            for locked in [false, true] {
                let read = Repo::<Post>::with_tombstones(Read).order_by(Post::id.asc());
                let read = read.filter(any_of([100, 110, 120, 130, 140, 150]));
                let read = read.select(Post::id);
                let read = unit(lab.pool(), For::Caller(policy()), async {
                    match locked {
                        true => read.for_update().all().await,
                        false => read.all().await,
                    }
                });
                let read = read.await.expect("answers");
                assert_eq!(read, left, "{place}, locked: {locked}, then {deletes}");
            }
            lab.execute(deletes).await;
        }
    }
    // The one chosen gives its place to the next once it is deleted.
    let posts = Repo::<Post>::unscoped;
    let latest = || posts().of(Author::latest_post, 1).select(Post::id);
    let last = || {
        let last = Author::posts.order_by(Post::id.desc()).limit(1);
        posts().of(last, 1).select(Post::id)
    };
    let mut lab = Lab::holding(BLOG).await;
    lab.execute("UPDATE post SET deleted_at = NULL").await;
    for chosen in [&latest as &dyn Fn() -> RepoSelect<Post, i64>, &last] {
        for policy in [
            opened(Post::id.is_in(chosen())),
            opened(Post::id.not_in(chosen())),
            barred(Post::id.is_in(chosen())),
        ] {
            let read = Repo::<Post>::scoped(Read).select(Post::id);
            let read = unit(lab.pool(), For::Caller(policy), read.all()).await;
            let refused = format!("{:?}", read.expect_err("a refusal"));
            let why = "a rule asks no relation with an order or a bound";
            assert!(refused.contains(why), "{refused}");
        }
    }
}

/// By the links of a row as by `has`: 110 and 120 are filed under the tag 1, 130 was.
#[tokio::test]
async fn deleting_a_tag_or_a_link_a_rule_goes_by_opens_nothing_and_lifts_nothing() {
    let filed = || {
        let posts = Repo::<Post>::unscoped().of(Tag::posts, 1);
        posts.select(Post::id)
    };
    let has = || Post::tags.has(Tag::id.eq(1));
    let mut lab = Lab::holding(BLOG).await;
    lab.execute(TAGS).await;
    lab.execute(
        "DELETE FROM post_tag; INSERT INTO post_tag VALUES (110, 1, 1, 0, true, NULL), \
         (120, 1, 1, 0, true, NULL), (130, 1, 1, 0, true, now())",
    )
    .await;
    for (opens, deletes) in [
        (&[110, 120][..], "UPDATE tag SET deleted_at = now()"),
        (&[], "UPDATE post_tag SET deleted_at = now()"),
        (&[], "SELECT 1"),
    ] {
        let all = [110, 120, 130, 140];
        for (place, (policy, left)) in [
            (barred(Post::id.is_in(filed())), &[140][..]),
            (barred(has()), &[140]),
            (opened(Post::id.not_in(filed())), &[140]),
            (opened(!has()), &[140]),
            (opened(Post::id.is_in(filed())), opens),
            (opened(has()), opens),
        ]
        .into_iter()
        .enumerate()
        {
            let read = Repo::<Post>::scoped(Read).filter(any_of(all));
            let read = read.order_by(Post::id.asc()).select(Post::id).all();
            let read = unit(lab.pool(), For::Caller(policy), read).await;
            let read = read.expect("answers");
            assert_eq!(read, left, "{place}, then {deletes}");
        }
        lab.execute(deletes).await;
    }
    let first = || {
        let posts = Repo::<Post>::unscoped().of(Tag::posts.limit(1), 1);
        posts.select(Post::id)
    };
    for policy in [
        opened(Post::id.is_in(first())),
        opened(Post::id.not_in(first())),
        barred(Post::id.is_in(first())),
    ] {
        let read = Repo::<Post>::scoped(Read).select(Post::id);
        let read = unit(lab.pool(), For::Caller(policy), read.all()).await;
        let refused = format!("{:?}", read.expect_err("a refusal"));
        let why = "a rule asks no relation with an order or a bound";
        assert!(refused.contains(why), "{refused}");
    }
}

/// Under each of them 110, by `ada`, is its caller's to write, and 150, by `mal`, is not.
#[tokio::test]
async fn a_rule_that_asks_a_select_holds_every_write() {
    let policies: [fn() -> Ability; 3] = [
        || opened(Post::author_id.is_in(votes().select(Vote::author_id))),
        || opened(Post::author_id.not_in(banned_ones())),
        || barred(Post::author_id.is_in(banned_ones())),
    ];
    for (place, policy) in policies.into_iter().enumerate() {
        let mut lab = Lab::holding(BLOG).await;
        lab.execute("INSERT INTO vote (post_id, author_id) VALUES (120, 1)")
            .await;
        let written = unit(lab.pool(), For::Caller(policy()), async {
            let title = |id| Repo::<Post>::update(id).set(Post::title, "New");
            title(110).await?;
            assert!(matches!(title(150).await, Err(RepoError::NotFound)));
            let both = || Post::id.eq(110) | Post::id.eq(150);
            let many = Repo::<Post>::update_many(both()).set(Post::title, "New");
            let many = many.await?;
            new("hers").set(Post::author_id, 1).await?;
            let hers = Repo::insert_many(several(["a", "b"], 1, 1)).await?;
            Ok([
                many,
                hers.len() as u64,
                Repo::<Post>::soft_delete_many(both()).await?,
                Repo::<Post>::restore_many(both()).await?,
                Repo::<Post>::delete_many(both()).await?,
            ])
        });
        let written = written.await.expect("her own");
        assert_eq!(written, [1, 2, 1, 1, 1], "{place}");
        let one = unit(lab.pool(), For::Caller(policy()), async {
            let his = new("his").set(Post::author_id, 5).await;
            assert_eq!(forbidden(his), ["author_id"]);
            Ok(())
        });
        assert!(matches!(one.await, Err(Failed::Unit(_))), "{place}");
        let two = unit(lab.pool(), For::Caller(policy()), async {
            let [hers, _] = several(["c", "d"], 1, 1);
            let [his] = several(["e"], 1, 5);
            let two = Repo::insert_many([hers, his]).await;
            assert_eq!(forbidden(two), ["org_id", "author_id"]);
            Ok(())
        });
        assert!(matches!(two.await, Err(Failed::Unit(_))), "{place}");
    }
}

/// `Update` and `Delete` on every post of the org, `Read` on those of author 1.
fn writer_of_all() -> For {
    For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Read, Post).when(Post::author_id.eq(1));
        org.can((Create, Update, Delete), Post);
        org.can(Read, Author);
    }))
}

/// 130 is by another, and its caller may write it, and not read it.
#[tokio::test]
async fn what_a_write_asks_of_a_row_its_caller_reads() {
    let lab = Lab::holding(BLOG).await;
    let titled = || Post::title.eq("Post 130");
    let kept = unit(lab.pool(), writer_of_all(), async {
        let many = Repo::<Post>::update_many(titled()).set(Post::title, "New");
        assert_eq!(many.await?, 0);
        // Nor is it told where the write points to a row, whose key is looked for.
        let pointing = Repo::<Post>::update_many(titled()).set(Post::author_id, 1);
        assert_eq!(pointing.await?, 0);
        assert_eq!(Repo::<Post>::soft_delete_many(titled()).await?, 0);
        assert_eq!(Repo::<Post>::delete_many(titled()).await?, 0);
        let computed = Repo::<Post>::update(130)
            .set(Post::title, expression!("{Post::title} || '!'" as String));
        let computed = computed.await;
        assert!(matches!(computed, Err(RepoError::NotFound)), "{computed:?}");
        let found = Repo::<Post>::scoped(Update).filter(titled());
        assert!(found.all().await?.is_empty());
        // A value asks nothing of the row, nor does its key.
        let plain = Repo::<Post>::update(130).set(Post::title, "New").await?;
        assert_eq!((plain.id, &*plain.title), (130, "New"));
        let by_key = Repo::<Post>::update_many(Post::id.eq(130)).set(Post::title, "Newer");
        assert_eq!(by_key.await?, 1);
        assert_eq!(Repo::<Post>::scoped(Update).all().await?.len(), POSTS.len());
        // What a write leaves is held to what they write alone: 110 is not theirs to read past it.
        let given = Repo::<Post>::update_many(Post::title.eq("Post 110")).set(Post::author_id, 5);
        assert_eq!(given.await?, 1);
        Repo::<Post>::update(110).set(Post::author_id, 1).await?;
        let own = Repo::<Post>::update_many(Post::title.eq("Post 110")).set(Post::title, "New");
        assert_eq!(own.await?, 1);
        Repo::<Post>::delete(130).await
    });
    kept.await.expect("what each says");
    // So does what a select asks past the key of rows of the same table, and nothing where it asks none.
    let selects = unit(lab.pool(), writer_of_all(), async {
        let read = || Repo::<Post>::scoped(Read);
        let named = read().filter(Post::title.eq("none")).select(Post::id);
        let but_named = Repo::<Post>::update_many(Post::id.not_in(named)).set(Post::title, "Ours");
        assert_eq!(but_named.await?, 1);
        let but_read = Post::id.not_in(read().select(Post::id));
        let but_read = Repo::<Post>::update_many(but_read).set(Post::title, "Theirs");
        assert_eq!(but_read.await?, 4);
        Ok(())
    });
    selects.await.expect("what each says");
    // 140 is by another too, and an upsert asks for the slug it meets it by.
    let one = || {
        new("p140")
            .set(Post::author_id, 1)
            .set(Post::status, PostStatus::Draft)
    };
    let many = || Repo::insert_many(several(["p110", "p140"], 1, 1));
    let nothing = None::<String>;
    let upserts: [Asking; 6] = [
        sent(one().or_update(Post::slug)),
        sent(one().or_update(Post::slug).set(Post::title, "New")),
        sent(
            one()
                .or_update(Post::slug)
                .set_if_some(Post::title, nothing.clone()),
        ),
        sent(many().or_update(Post::slug)),
        sent(many().or_update(Post::slug).set(Post::title, "New")),
        sent(
            many()
                .or_update(Post::slug)
                .set_if_some(Post::title, nothing),
        ),
    ];
    for (place, upsert) in upserts.into_iter().enumerate() {
        let met = unit(lab.pool(), writer_of_all(), upsert).await;
        let held = matches!(met, Err(Failed::Repo(RepoError::UniqueViolation(_))));
        assert!(held, "{place}: {met:?}");
    }
    let own = many_met!(false, or_update(Post::slug).set(Post::title, "New"));
    let writer = For::Caller(ability(|rules| {
        let mut org = rules.tenant(1);
        org.can(Manage, Post).when(Post::author_id.eq(1));
        org.can(Read, Author);
    }));
    let own = unit(lab.pool(), writer, own).await;
    assert!(own.is_ok(), "{own:?}");
}
