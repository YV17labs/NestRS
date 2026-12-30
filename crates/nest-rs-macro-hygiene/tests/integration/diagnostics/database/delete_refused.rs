//! A delete of many rows says which, a soft one takes an entity whose deleted rows stay, and what
//! it takes with them stays too.

use nest_rs::authz::Read;
use nest_rs_database::__private::{BelongsTo, Timestamp};
use nest_rs_orm::__private::Repo;
use nest_rs_orm_macros::entity;

#[entity]
pub struct Post {
    pub id: i64,
    pub deleted_at: Option<Timestamp>,
}

#[entity]
pub struct Tag {
    pub id: i64,
    pub post_id: i64,
    #[relation(on_delete = cascade)]
    pub post: BelongsTo<Post>,
}

fn main() {
    let _ = Repo::<Tag>::soft_delete(1);
    let _ = Repo::<Tag>::restore(1);
    let _ = Repo::<Tag>::with_tombstones(Read);
    let _ = Repo::<Post>::delete_many();
    let _ = Repo::<Post>::soft_delete_many(Tag::id.eq(1));
    let _ = Repo::<Post>::delete_many(Some(7).map(|id| Post::id.eq(id)));
}
