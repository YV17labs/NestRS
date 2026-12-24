//! An entity compiles where its developer forbids the lints its constants would meet, and
//! writes no `#[allow]`, which `forbid` refuses: each error here is an item of the
//! developer's own.

#![forbid(missing_docs, non_upper_case_globals, dead_code)]

use nest_rs_orm_macros::entity;

/// A post.
#[entity]
pub struct Post {
    /// Its key.
    pub id: i64,
    /// What it is.
    pub r#type: String,
}

#[entity]
struct Draft {
    id: i64,
}

pub struct Undocumented;

const lower: i64 = 1;

fn unread() {}

fn main() {
    let draft = Draft { id: lower };
    assert_eq!(draft.id, 1);
}
