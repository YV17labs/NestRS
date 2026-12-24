//! An update sets a column of its entity to what the column holds, and leaves its key and its
//! dates.

use nest_rs::database::__private::{Lease, Timestamp, Update};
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

fn post() -> Update<Post> {
    Update::unscoped(7)
}

async fn update(lease: &mut Lease) {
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
    let _ = post().run(lease).await;
}

fn main() {}
