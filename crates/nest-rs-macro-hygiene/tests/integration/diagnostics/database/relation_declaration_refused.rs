//! What points to an entity is found by a column of its own entity, which holds what finds a row
//! here; and what is asked of it is asked of that entity.

use nest_rs::database::__private::{BelongsTo, HasMany, HasOne};
use nest_rs_orm_macros::entity;

#[entity]
pub struct Author {
    pub id: i64,
    pub name: String,
    pub posts: HasMany<Post>,
    #[relation(key = writer_id)]
    pub written: HasMany<Post>,
    #[relation(key = title)]
    pub titled: HasMany<Post>,
    #[relation(filter = Author::name.eq("ada"))]
    pub filtered: HasMany<Post>,
    #[relation(order_by = Author::id.asc())]
    pub latest: HasOne<Post>,
    #[relation(order_by = Post::rank.desc())]
    pub ranked: HasOne<Post>,
    #[relation(filter = Post::rank.eq(asked))]
    pub asked: HasMany<Post>,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub rank: Option<i64>,
    pub author_id: i64,
    pub author: BelongsTo<Author>,
}

#[entity]
pub struct Tag {
    #[column(key)]
    pub post_id: i64,
    #[column(key)]
    pub word: String,
    pub uses: HasMany<Use>,
}

#[entity]
pub struct Use {
    pub id: i64,
    pub tag_id: i64,
}

fn main() {}
