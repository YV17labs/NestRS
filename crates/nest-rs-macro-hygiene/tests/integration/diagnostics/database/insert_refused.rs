//! An insert takes the struct of its entity, whole, and computes nothing from a row; one its caller
//! is granted leaves its key, its dates and what is granted out of that struct.

use nest_rs::database::__private::{Json, Timestamp};
use nest_rs_orm::__private::Repo;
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
    #[column(tenant)]
    pub org_id: i64,
    pub title: String,
    #[column(default)]
    pub views: i64,
    pub preferences: Json<Vec<String>>,
    pub created_at: Timestamp,
}

fn copy(post: Post, new: NewPost) {
    let _ = NewPost { title: "A".into() };
    let _ = NewPost { org_id: 7, ..new.clone() };
    let _ = Repo::<Post>::insert(post);
    let _ = Repo::<NewPost>::all();
    let new = Repo::insert(new);
    let _ = new.set(Post::views, Post::views + 1);
}

fn date(new: NewPost, then: Timestamp) {
    let _ = Repo::unscoped().insert(new.clone()).set(Post::created_at, then);
    let _ = Repo::insert(new.clone()).set(Post::created_at, then);
    let _ = Repo::insert(new).set(Post::id, 7);
}

fn meet(new: NewPost) {
    let _ = Repo::insert(new.clone()).set(Post::preferences.path("a"), "b");
    let _ = Repo::insert(new.clone()).or_existing(User::email);
    let _ = Repo::insert(new.clone()).or_existing("title");
    let _ = Repo::<Post>::insert(new.set(Post::views, 1));
}

#[entity]
pub struct Country {
    #[column(key)]
    pub code: String,
    #[column(generated, unique)]
    pub folded: String,
}

fn meet_by_what_the_database_computes(new: NewCountry) {
    let _ = Repo::insert(new).or_update(Country::folded);
}

fn main() {}
