//! A column the database computes is never one a delete writes.

use nest_rs_orm_macros::entity;

#[entity(soft_delete)]
pub struct Post {
    pub id: i64,
    #[column(generated)]
    pub deleted_at: Option<Timestamp>,
    #[column(generated)]
    pub author_id: Option<i64>,
    #[relation(on_delete = set_null)]
    pub author: BelongsTo<User>,
    #[column(generated)]
    pub owner_id: i64,
    #[relation(on_delete = cascade)]
    pub owner: BelongsTo<User>,
}

fn main() {}
