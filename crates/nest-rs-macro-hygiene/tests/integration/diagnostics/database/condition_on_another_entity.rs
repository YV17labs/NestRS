//! A select takes conditions on the entity it reads, and a column stands beside those of
//! its own row alone.

use nest_rs::database::__private::Select;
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
    let _ = Select::<Post>::unscoped().filter(Comment::post_id.eq(1));
    let _ = Comment::post_id.eq(Post::id);
}
