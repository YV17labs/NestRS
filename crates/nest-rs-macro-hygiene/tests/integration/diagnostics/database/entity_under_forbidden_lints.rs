//! An entity compiles where its developer forbids the lints its constants would meet, and
//! writes no `#[allow]`, which `forbid` refuses: each error here is an item of the
//! developer's own.

#![forbid(missing_docs, non_upper_case_globals, dead_code)]

use nest_rs_orm_macros::{column_enum, column_type, entity};

/// A post.
#[entity]
pub struct Post {
    /// Its key.
    pub id: i64,
    /// What it is.
    pub r#type: String,
    /// Who hears of it.
    pub email: Email,
    /// Where it stands.
    pub status: Status,
}

/// Where a post stands.
#[column_enum]
pub enum Status {
    /// Read by its author alone.
    Draft,
    /// Read by all.
    Published,
}

/// Where someone is written to.
#[column_type(String)]
pub struct Email(String);

impl TryFrom<String> for Email {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.contains('@').then_some(Self(text)).ok_or("no @")
    }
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
