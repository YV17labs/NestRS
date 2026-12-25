//! An update sets a column of its entity to what the column holds, leaves its key and its
//! dates, and says something before it runs.

use nest_rs::database::__private::Timestamp;
use nest_rs_orm::__private::{Repo, RepoUpdate};
use nest_rs_orm_macros::{column_group, entity};

#[column_group]
pub struct Address {
    pub street: String,
    pub city: String,
}

#[entity]
pub struct User {
    pub id: i64,
    pub name: String,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub nick: Option<String>,
    pub views: i64,
    #[column(generated)]
    pub total: i64,
    pub billing: Option<Address>,
    pub updated_at: Timestamp,
}

fn post() -> RepoUpdate<Post> {
    Repo::update(7)
}

async fn update() {
    let _ = post().set(Post::views, "12");
    let _ = post().set(Post::title, None::<String>);
    let _ = post().set(Post::title, Post::nick);
    let _ = post().set(Post::nick, Some("x"));
    let _ = post().set(Post::billing.city, None::<String>);
    let _ = post().set(Post::id, 8);
    let _ = post().set(Post::updated_at, Timestamp::now());
    let _ = post().set(Post::total, 8);
    let _ = post().set(User::name, "x");
    let _ = post().set(Post::title, Post::title + 1);
    let _ = post().await;
    let _ = Repo::<Post>::update_many(Post::views.gt(7)).await;
    let _ = Repo::<Post>::update_many(User::name.eq("x"));
}

fn main() {}
