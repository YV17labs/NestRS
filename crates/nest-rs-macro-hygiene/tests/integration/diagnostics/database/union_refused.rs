//! The sides of a union answer one type, a value two rows are told apart by, and its order is said of
//! the first.

use nest_rs::authz::Read;
use nest_rs::core::Secret;
use nest_rs_database::__private::BelongsTo;
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub token: Secret<String>,
    pub author_id: i64,
    pub author: BelongsTo<Author>,
}

#[entity]
pub struct Video {
    pub id: i64,
    pub name: String,
}

#[entity]
pub struct Author {
    pub id: i64,
}

fn refused() {
    let posts = || Repo::<Post>::scoped(Read);
    let videos = || Repo::<Video>::scoped(Read);
    let _ = posts().union(videos());
    let _ = posts().select(Post::id).union(videos().select(Video::name));
    let _ = posts().with(Post::author).union(posts().with(Post::author));
    let _ = posts().select(Post::token).union(posts().select(Post::token));
    let ids = posts().select(Post::id).union(videos().select(Video::id));
    let _ = ids.order_by(Video::id.desc());
}

fn main() {}
