//! One value of the one row a relation reaches, or what the many add up to, and never the other.

use nest_rs::authz::Read;
use nest_rs::database::__private::{BelongsTo, HasMany};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Author {
    pub id: i64,
    pub name: String,
    pub posts: HasMany<Post>,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub author_id: Option<i64>,
    pub author: BelongsTo<Author>,
}

fn refused() {
    Author::posts.select(Post::title);
    Post::author.count();
    Post::author.aggregate(Author::id.max());
    Post::author.select((Author::id, Author::name));
    Post::author.select(Post::title);
    Author::posts.aggregate(Post::title);
    Repo::<Author>::scoped(Read).with(Post::author.select(Author::name));
    Repo::<Post>::scoped(Read).order_by(Post::author.select(Author::name).asc());
}

fn main() {}
