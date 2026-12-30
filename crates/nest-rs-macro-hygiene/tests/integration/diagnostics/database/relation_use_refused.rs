//! A relation is added to the rows of the entity that declares it, one member at a time, and is
//! never read off one of them.

use nest_rs::database::__private::{BelongsTo, HasMany};
use nest_rs::authz::Read;
use nest_rs_orm::__private::{Repo, RepoError};
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    pub id: i64,
    pub name: String,
    #[relation(key = author_id)]
    pub posts: HasMany<Post>,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub author_id: i64,
    pub author: BelongsTo<User>,
}

#[entity]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    pub post: BelongsTo<Post>,
}

async fn refused() -> Result<(), RepoError> {
    let posts = || Repo::<Post>::scoped(Read);
    posts().with(Comment::post);
    Repo::<Comment>::scoped(Read).with(Comment::post.with(User::posts));
    posts().with(String::new());
    posts().with(Post::author_id);
    posts().with(Post::author.limit(3));
    posts().with(Post::author.order_by(User::name.asc()));
    posts().of(Post::author, 1);
    posts().of(User::posts.with(Post::author), 1);
    Repo::<User>::scoped(Read).filter(User::posts.with(Post::author).exists());
    let post = posts().one().await?.unwrap();
    post.author;
    Ok(())
}

fn nine() {
    let four = Repo::<Post>::scoped(Read)
        .with(Post::author)
        .with(Post::author)
        .with(Post::author)
        .with(Post::author);
    let eight = four
        .with(Post::author)
        .with(Post::author)
        .with(Post::author)
        .with(Post::author);
    eight.with(Post::author);
}

fn main() {}
