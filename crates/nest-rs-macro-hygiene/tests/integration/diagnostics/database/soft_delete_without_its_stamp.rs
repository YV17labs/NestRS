//! A soft delete needs the field that says it: `deleted_at`.

use nest_rs_orm_macros::entity;

#[entity(soft_delete)]
pub struct Post {
    pub id: i64,
}

fn main() {}
