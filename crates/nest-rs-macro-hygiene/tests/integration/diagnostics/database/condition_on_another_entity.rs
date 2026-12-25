//! A select takes conditions on the entity it reads, and a column stands beside those of
//! its own row alone.

use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
}

#[entity]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
}

fn main() {
    let _ = Repo::<Post>::unscoped().filter(Comment::post_id.eq(1));
    let _ = Comment::post_id.eq(Post::id);
}
