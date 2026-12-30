//! A row belongs to one tenant, by one column.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    #[column(tenant)]
    pub org_id: i64,
    #[column(tenant)]
    pub region_id: i64,
    pub title: String,
}

fn main() {}
