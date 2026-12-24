//! An insert takes the struct of its entity, whole, and computes nothing from a row.

use nest_rs::database::__private::{Insert, Timestamp};
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    pub id: i64,
    #[column(unique)]
    pub email: String,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    #[column(default)]
    pub views: i64,
    pub body: String,
    pub created_at: Timestamp,
}

fn copy(post: Post, new: NewPost) {
    let _ = NewPost { title: "A".into() };
    let _ = Insert::unscoped(post);
    let _ = Insert::unscoped(new).set(Post::views, Post::views);
}

fn main() {}
