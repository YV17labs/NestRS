//! A column is compared with a value of its own type, and a null with nothing.

use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub votes: Option<i64>,
    pub rank: i32,
    pub token: nest_rs::core::Secret<String>,
}

fn main() {
    let _ = Post::title.eq(3);
    let _ = Post::votes.eq(Some(3));
    let _ = Post::votes.is_in(["three"]);
    let _ = Post::id.is_null();
    let _ = Post::votes.contains("3");
    let _ = Post::votes.eq(&Some(3));
    let _ = Post::token.eq("x");
    let _ = Post::votes.eq(None);
    let _ = Post::rank.eq(Repo::<Post>::unscoped().aggregate(Post::id.max()));
}
