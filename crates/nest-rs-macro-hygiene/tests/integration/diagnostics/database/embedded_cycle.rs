//! Two entities that embed each other: an answer has an end.

use nest_rs::database::__private::{BelongsTo, HasMany};
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    #[expose]
    pub id: i64,
    #[expose(embed)]
    pub posts: HasMany<Post>,
}

#[entity]
pub struct Post {
    #[expose]
    pub id: i64,
    pub user_id: i64,
    #[expose(embed)]
    pub user: BelongsTo<User>,
}

fn main() {}
