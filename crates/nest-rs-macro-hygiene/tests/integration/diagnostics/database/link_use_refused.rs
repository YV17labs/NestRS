//! A relation of links is asked of the row it reaches or of the link, and is written by the keys of the rows
//! it links.

use nest_rs::authz::Read;
use nest_rs::database::__private::{BelongsTo, BelongsToMany, HasMany, Link};
use nest_rs_orm::__private::{Repo, RepoError};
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

async fn refused(tag: Tag, ids: Vec<i64>) -> Result<(), RepoError> {
    let posts = || Repo::<Post>::scoped(Read);
    posts().filter(Post::tags.has(Comment::id.eq(1)));
    posts().with(Post::tags.filter(Post::title.eq("a")));
    posts().with(Post::tags.order_by(Comment::id.asc()));
    posts().with(Post::tags.select(Tag::name));
    posts().with(Post::tags.aggregate(Tag::score.max()));
    posts().with(Post::tags.with(PostTag::position));
    posts().with(Post::tags.with(Comment));
    Repo::attach(Post::comments, 1, [1]).await?;
    Repo::attach(Post::tags, 1, [tag]).await?;
    Repo::attach(Post::tags, 1, ["rust"]).await?;
    Repo::attach(Post::tags, 1, &ids).await?;
    Repo::detach(Post::tags, 1, [Link::to(1)]).await?;
    Repo::sync(Post::tags, 1, [Link::to(1).set(Tag::name, "rust")]).await?;
    Ok(())
}

fn main() {}
