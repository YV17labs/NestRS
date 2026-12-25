//! An order of a column that may be null says where its nulls go.

use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub votes: Option<i64>,
}

fn main() {
    let _ = Repo::unscoped().order_by(Post::votes.desc());
}
