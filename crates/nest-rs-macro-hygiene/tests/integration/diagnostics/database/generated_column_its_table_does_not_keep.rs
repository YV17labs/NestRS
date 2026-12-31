//! A column the server computes as it reads it, `generated = virtual`, has no index: it is no key of
//! its entity nor of a relation, and neither `unique` nor `index` is said of it.

use nest_rs_orm_macros::entity;

#[entity(unique(votes, twice), index(thrice, votes))]
pub struct Post {
    pub id: i64,
    pub votes: i64,
    #[column(generated = virtual, unique)]
    pub twice: i64,
    #[column(generated = virtual, index)]
    pub thrice: i64,
    #[column(generated = virtual)]
    pub author_id: i64,
    pub author: BelongsTo<Author>,
}

#[entity]
pub struct Author {
    #[column(generated = virtual)]
    pub id: i64,
    #[column(generated, unique)]
    pub kept: i64,
    #[column(generated = virtual)]
    pub shown: i64,
    #[relation(to = shown)]
    pub posts: HasMany<Post>,
}

fn main() {}
