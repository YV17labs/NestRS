//! `deleted_at` holds an instant, and none while the row lives.

use nest_rs::database::__private::Timestamp;
use nest_rs_orm_macros::entity;

#[entity(soft_delete)]
pub struct Post {
    pub id: i64,
    pub deleted_at: Timestamp,
}

#[entity(soft_delete)]
pub struct Comment {
    pub id: i64,
    pub deleted_at: Option<i64>,
}

fn main() {}
