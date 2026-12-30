//! A relation goes by one column on each side: a row found by two takes a `to`, one column
//! that finds it.

use nest_rs::database::__private::BelongsTo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Vote {
    #[column(key)]
    pub post_id: i64,
    #[column(key)]
    pub user_id: i64,
}

#[entity]
pub struct Report {
    pub id: i64,
    pub vote_id: i64,
    pub vote: BelongsTo<Vote>,
    pub seat_id: i64,
    #[relation(to = seat)]
    pub seat: BelongsTo<Vote>,
}

fn main() {}
