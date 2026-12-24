//! An insert takes the struct of its entity, whole, and computes nothing from a row.

use nest_rs::database::__private::{Insert, Json, Timestamp};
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
    pub preferences: Json<Vec<String>>,
    pub created_at: Timestamp,
}

fn copy(post: Post, new: NewPost) {
    let _ = NewPost { title: "A".into() };
    let _ = Insert::unscoped(post);
    let new = Insert::unscoped(new);
    let _ = new.set(Post::views, Post::views + 1);
}

fn meet(new: NewPost) {
    let _ = Insert::unscoped(new.clone()).set(Post::preferences.path("a"), "b");
    let _ = Insert::unscoped(new.clone()).or_existing(User::email);
    let _ = Insert::unscoped(new).or_existing("title");
}

fn main() {}
