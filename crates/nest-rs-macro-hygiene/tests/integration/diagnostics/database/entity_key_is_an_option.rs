//! A key is never null: a row with none is found by nothing.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: Option<i64>,
}

fn main() {}
