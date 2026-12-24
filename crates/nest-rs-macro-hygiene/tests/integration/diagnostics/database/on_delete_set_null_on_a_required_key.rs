//! Deleting the row a key points to empties it only where it may be null.

use nest_rs::database::__private::BelongsTo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    pub id: i64,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub author_id: i64,
    #[relation(on_delete = set_null)]
    pub author: BelongsTo<User>,
}

fn main() {}
