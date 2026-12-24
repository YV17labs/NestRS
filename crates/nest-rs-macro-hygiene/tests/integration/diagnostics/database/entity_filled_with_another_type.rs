//! What fills a column gives it a value it holds.

use nest_rs::database::__private::{Date, Timestamp};
use nest_rs_orm_macros::entity;

#[entity]
pub struct Country {
    pub id: String,
    #[column(default = 3)]
    pub name: String,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub created_at: Date,
    pub updated_at: Option<Timestamp>,
}

fn main() {}
