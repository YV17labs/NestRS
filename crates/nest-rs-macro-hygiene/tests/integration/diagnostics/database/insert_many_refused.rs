//! A list to insert holds the rows of its entity, each its `New…` or one and what `.set` says of it:
//! its key and its dates in a list of `unscoped()` alone.

use nest_rs::database::__private::{NewRow, Timestamp};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Tag {
    pub id: i64,
    pub name: String,
    #[column(default)]
    pub position: i32,
    pub created_at: Timestamp,
}

#[entity]
pub struct Post {
    pub id: i64,
    pub title: String,
}

fn of_another(post: NewPost) {
    let _ = Repo::<Tag>::insert_many([post]);
}

fn dated(tag: NewTag, then: Timestamp) {
    let _ = Repo::<Tag>::insert_many([tag.set(Tag::created_at, then)]);
}

fn dated_apart(tag: NewTag, then: Timestamp) {
    let tag: NewRow<Tag, ()> = tag.set(Tag::created_at, then);
    let _ = Repo::<Tag>::insert_many([tag]);
}

fn of_two_kinds(tag: NewTag) {
    let _ = Repo::<Tag>::insert_many([tag.clone().set(Tag::position, 1), tag]);
}

fn of_another_type(tag: NewTag) {
    let _ = tag.set(Tag::position, "first");
}

fn computed(tag: NewTag) {
    let _ = Repo::<Tag>::insert_many([tag.set(Tag::position, Tag::position + 1)]);
}

fn read_already(tags: Vec<Tag>) {
    let _ = Repo::<Tag>::insert_many(tags);
}

fn taken(tag: NewTag, then: Timestamp) {
    let _ = Repo::<Tag>::insert_many([tag.clone().set(Tag::position, 1), tag.clone().into()]);
    let _ = Repo::<Tag>::unscoped().insert_many([tag.clone().set(Tag::created_at, then)]);
    let _ = Repo::<Tag>::insert_many(vec![tag]).set(Tag::position, 2);
}

fn main() {}
