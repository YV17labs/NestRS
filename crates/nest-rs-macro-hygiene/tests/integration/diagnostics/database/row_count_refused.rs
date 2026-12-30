//! A count of rows is a `u64`: a list's `len()` is made one where it is asked.

use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
}

fn main() {
    let count: usize = 20;
    let _ = Repo::<Post>::unscoped().limit(count);
}
