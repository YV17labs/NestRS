//! One thing fills a column an insert leaves out: its name, or one word.

use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    #[column(default = 7)]
    pub id: i64,
    #[column(granted, default = 3)]
    pub org_id: i64,
    #[column(generated, default)]
    pub total: i64,
    #[column(default)]
    pub created_at: nest_rs::database::__private::Timestamp,
}

fn main() {}
