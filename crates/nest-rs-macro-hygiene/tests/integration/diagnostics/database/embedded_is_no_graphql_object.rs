//! What a GraphQL object embeds is one too.

use nest_rs::database::__private::BelongsTo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    #[expose]
    pub id: i64,
}

#[entity]
#[expose(graphql)]
pub struct Post {
    #[expose]
    pub id: i64,
    pub author_id: i64,
    #[expose(embed)]
    pub author: BelongsTo<User>,
}

fn main() {}
