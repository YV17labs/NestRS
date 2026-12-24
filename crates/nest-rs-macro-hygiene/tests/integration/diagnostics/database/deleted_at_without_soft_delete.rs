//! A field that says when its row was deleted, on an entity that does not say
//! `soft_delete`, would have its deleted rows read. The column under another name of the
//! entity's is a column like any other.

use nest_rs::database::__private::Timestamp;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub deleted_at: Option<Timestamp>,
}

#[entity]
pub struct Audit {
    pub id: i64,
    #[column(name = "deleted_at")]
    pub removed_at: Option<Timestamp>,
}

#[entity]
pub struct Tally {
    pub id: i64,
    pub deleted_at: i64,
}

/// `soft_delete` may stand in what the first refusal leaves unread.
#[entity(table = a post, soft_delete)]
pub struct Comment {
    pub id: i64,
    pub deleted_at: Option<Timestamp>,
}

#[entity(soft_delete)]
pub struct Draft {
    pub id: i64,
    pub r#deleted_at: Option<Timestamp>,
}

#[entity]
pub struct Country {
    pub r#id: i64,
}

fn main() {}
