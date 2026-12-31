//! A relation of links is asked of the row it reaches or of the link.

use nest_rs::authz::Read;
use nest_rs::database::__private::{BelongsTo, BelongsToMany, HasMany};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    #[relation(order_by = PostTag::position.asc())]
    pub tags: BelongsToMany<Tag, PostTag>,
    pub comments: HasMany<Comment>,
}

#[entity]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub score: i64,
}

#[entity]
pub struct PostTag {
    #[column(key)]
    pub post_id: i64,
    pub post: BelongsTo<Post>,
    #[column(key)]
    pub tag_id: i64,
    pub tag: BelongsTo<Tag>,
    pub position: i64,
}

#[entity]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub post: BelongsTo<Post>,
}

fn refused() {
    let posts = || Repo::<Post>::scoped(Read);
    posts().filter(Post::tags.has(Comment::id.eq(1)));
    posts().with(Post::tags.filter(Post::title.eq("a")));
    posts().with(Post::tags.order_by(Comment::id.asc()));
    posts().with(Post::tags.select(Tag::name));
    posts().with(Post::tags.aggregate(Tag::score.max()));
    posts().with(Post::tags.with(PostTag::position));
    posts().with(Post::tags.with(Comment));
}

fn main() {}
