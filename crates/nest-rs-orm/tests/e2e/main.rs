//! `migrate` as a process and `Repo` in a unit of work, against the suite's Postgres, each test
//! on a database of its own.

#![allow(
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::panic,
    clippy::print_stdout,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

#[path = "../harness/accounts.rs"]
#[expect(dead_code, reason = "no test reads a row of it")]
mod accounts;
mod advisory_lock;
#[path = "../harness/blog.rs"]
#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
mod blog;
#[path = "../harness/child.rs"]
mod child;
#[path = "../harness/countries.rs"]
mod countries;
mod draft;
mod ended;
mod exposure;
mod factory;
#[path = "../harness/lab.rs"]
mod lab;
mod link;
mod migrations;
mod parents;
#[path = "../harness/press.rs"]
#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
mod press;
#[path = "../harness/projects.rs"]
#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
mod projects;
mod readable_rows;
mod relation;
mod relation_criteria;
mod relay;
mod repo_aggregate;
mod repo_chunks;
mod repo_deletion;
mod repo_group_by;
mod repo_insert;
mod repo_insert_many;
mod repo_insert_many_or_existing;
mod repo_insert_many_or_update;
mod repo_load;
mod repo_lock;
mod repo_scope;
mod repo_select;
mod repo_sync;
mod repo_union;
mod repo_update;
mod retry;
mod row_judge;
#[path = "../harness/sales.rs"]
#[expect(
    dead_code,
    reason = "a row is read whole, and no test looks at all of it"
)]
mod sales;
mod search_path;
mod seed;
mod seeded_factory;
mod slug;
mod testing;
mod truth;
mod waited_write;

/// The blog of two orgs, as its entities declare it and filled alike for both.
const BLOG: &[nest_rs_orm::__private::Migration] =
    nest_rs_orm_macros::migrations!["20260103_000000_create_blog", "20260104_000000_fill_blog"];
