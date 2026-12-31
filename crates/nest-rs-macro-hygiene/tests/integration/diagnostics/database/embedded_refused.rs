//! A row goes out with all it embeds, in the order of its fields, and with nothing beside.

use nest_rs::database::__private::{BelongsTo, HasMany};
use nest_rs_orm::__private::Expose;
use nest_rs_orm_macros::entity;

#[entity]
pub struct User {
    #[expose]
    pub id: i64,
    pub team_id: i64,
    #[expose(embed)]
    pub team: BelongsTo<Team>,
}

#[entity]
pub struct Team {
    #[expose]
    pub id: i64,
}

#[entity]
pub struct Tag {
    #[expose]
    pub id: i64,
    pub post_id: i64,
}

#[entity]
pub struct Post {
    #[expose]
    pub id: i64,
    pub author_id: i64,
    #[expose(embed)]
    pub author: BelongsTo<User>,
    #[expose(embed)]
    pub tags: HasMany<Tag>,
}

/// Exposes nothing, and is embedded.
#[entity]
pub struct Audit {
    pub id: i64,
    pub page_id: i64,
}

#[entity]
pub struct Page {
    #[expose]
    pub id: i64,
    #[expose(embed)]
    pub audits: HasMany<Audit>,
}

type Author = Option<(User, Option<Team>)>;

fn alone(post: Post) -> ExposedPost {
    post.expose()
}

fn listed(posts: Vec<Post>) -> Vec<ExposedPost> {
    posts.expose()
}

fn in_another_order(posts: Vec<(Post, Vec<Tag>, Author)>) {
    let _ = posts.expose();
}

fn with_a_value_beside(post: (Post, Author, Vec<Tag>, i64), team: (Team, i64)) {
    let _ = post.expose();
    let _ = team.expose();
}

fn without_one(post: Option<(Post, Author)>) {
    let _ = post.expose();
}

/// The team of its author is not read.
fn with_half_of_one(post: (Post, Option<User>, Vec<Tag>)) {
    let _ = post.expose();
}

fn main() {}
