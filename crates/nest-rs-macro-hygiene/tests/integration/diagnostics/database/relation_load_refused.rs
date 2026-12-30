//! A relation is loaded into rows of the entity that declares it, one or a list of them.

use nest_rs::database::__private::{BelongsTo, HasMany};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub comments: HasMany<Comment>,
}

#[entity]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub post: BelongsTo<Post>,
}

fn refused(post: Post, comments: [Comment; 2]) {
    let [comment, another] = comments;
    let _ = Repo::<Post>::load(String::new(), Post::comments);
    let _ = Repo::<Post>::load(Some(another), Post::comments);
    let _ = Repo::<Post>::load(post, Comment::post);
    let _ = Repo::<Post>::load(comment, Post::comments);
}

fn main() {}
