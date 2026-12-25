//! Covers `src/repo_scope.rs`: every path to a row under two tenants, each filter it holds taken
//! away in turn.

use std::fmt::Write as _;
use std::ops::Range;

use nest_rs_authz::__private::RowRules;
use nest_rs_authz::{Delete, Read};
use nest_rs_database::__private::{Entity, Statement, Value};
use nest_rs_orm::__private::{Repo, RepoSelect};

use crate::BLOG;
use crate::blog::{Author, Comment, For, Post, ability, unit};
use crate::lab::Lab;

/// What the people of an org may do: the posts of an author of theirs who is not banned are
/// theirs too to delete.
fn rules(rules: &mut RowRules<'_>, org: i64) {
    let mut org = rules.tenant(org);
    org.can(Read, (Author, Post, Comment));
    org.can(Delete, Post)
        .when(Post::author.has(Author::banned.eq(false)));
}

/// `statement` with each value it binds written in it.
fn told(statement: &Statement) -> String {
    let mut text = statement.text().to_owned();
    for (place, value) in statement.values().iter().enumerate().rev() {
        let value = match value {
            Value::BigInt(number) => number.to_string(),
            Value::Bool(held) => held.to_string(),
            Value::Text(text) => format!("'{text}'"),
            other => panic!("no path binds {other:?}"),
        };
        text = text.replace(&format!("${}::", place + 1), &format!("{value}::"));
    }
    text
}

/// Where `text` holds a row to its tenant, or to being live.
fn filters(text: &str) -> Vec<Range<usize>> {
    let ends = [r#"."deleted_at" IS NULL"#, r#"."org_id" = 1::bigint"#];
    let mut found: Vec<_> = ends
        .iter()
        .flat_map(|end| text.match_indices(end))
        .map(|(at, end)| text[..at].rfind('t').expect("its row's name")..at + end.len())
        .collect();
    found.sort_by_key(|place| place.start);
    found
}

/// The rows one path answers a caller of org 1, and how many filters it holds.
struct Path {
    said: &'static str,
    text: String,
    answers: Vec<i64>,
    filters: usize,
}

async fn path<E: Entity>(
    lab: &Lab,
    said: &'static str,
    select: RepoSelect<E>,
    (filters, answers): (usize, &[i64]),
) -> Path {
    let caller = For::Caller(ability(|of| rules(of, 1)));
    let written = unit(&lab.pool(), caller, async { select.statement() }).await;
    Path {
        said,
        text: told(&written.expect("a statement")),
        answers: answers.to_vec(),
        filters,
    }
}

async fn answered(lab: &mut Lab, text: &str) -> Vec<i64> {
    let rows: Vec<(i64,)> = lab.rows(text).await;
    let mut ids: Vec<i64> = rows.into_iter().map(|(id,)| id).collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn every_table_a_path_names_holds_the_filter_of_its_tenant_and_of_its_live_rows() {
    let mut lab = Lab::holding(BLOG).await;
    let unbanned = || Post::author.has(Author::banned.eq(false));
    let by_others = || Post::author.has(Author::id.ne(1) & Author::id.ne(5));
    let any_of = |ids: [i64; 3]| {
        ids.map(|id| Post::id.eq(id))
            .into_iter()
            .reduce(|a, b| a | b)
    };
    let any_of = any_of([110, 111, 210]).expect("a condition");
    let posts: &[i64] = &[100, 110, 120, 130, 140, 150];
    let (read, every) = (|| Repo::<Post>::scoped(Read), Repo::<Post>::unscoped);
    let paths = [
        path(&lab, "all", read(), (2, posts)).await,
        path(
            &lab,
            "one",
            read().order_by(Post::id.desc()).limit(1),
            (2, &[150]),
        )
        .await,
        path(&lab, "any of", read().filter(any_of), (2, &[110])).await,
        path(&lab, "a relation", read().filter(unbanned()), (4, &[110])).await,
        // An author of another org, or deleted, is no author to its reader.
        path(
            &lab,
            "none related",
            read().filter(!by_others()),
            (4, posts),
        )
        .await,
        path(
            &lab,
            "a relation of a relation",
            Repo::<Comment>::scoped(Read).filter(Comment::post.has(unbanned())),
            (6, &[1100]),
        )
        .await,
        path(
            &lab,
            "with the deleted",
            Repo::<Post>::with_tombstones(Read),
            (1, &[]),
        )
        .await,
        // The relation is the grant's own, held to live rows alone.
        path(
            &lab,
            "to delete",
            Repo::<Post>::scoped(Delete),
            (2, &[110, 111, 130, 131]),
        )
        .await,
        path(&lab, "unscoped", every(), (1, &[])).await,
        path(
            &lab,
            "unscoped, a relation",
            every().filter(!by_others()),
            (2, &[]),
        )
        .await,
    ];
    let mut report = String::new();
    for path in paths {
        let answers = answered(&mut lab, &path.text).await;
        if !path.answers.is_empty() {
            assert_eq!(answers, path.answers, "{}: {}", path.said, path.text);
        }
        let filters = filters(&path.text);
        assert_eq!(filters.len(), path.filters, "{}: {}", path.said, path.text);
        for filter in filters {
            let (before, after) = (&path.text[..filter.start], &path.text[filter.end..]);
            let without = format!("{before}true{after}");
            if answered(&mut lab, &without).await == answers {
                let _ = writeln!(
                    report,
                    "{}: nothing misses `{}`",
                    path.said, &path.text[filter]
                );
            }
        }
    }
    assert!(report.is_empty(), "{report}");
}
