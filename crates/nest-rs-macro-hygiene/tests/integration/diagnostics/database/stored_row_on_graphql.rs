//! A stored row is no type of a schema: an operation answers what `.expose()` makes of it, and reads
//! an input.

use nest_rs::graphql::async_graphql::{Json, SimpleObject};
use nest_rs::graphql::{operations, resolver};
use nest_rs_orm_macros::entity;

#[entity]
#[expose(graphql)]
pub struct Post {
    #[expose]
    pub id: i64,
    pub notes: String,
}

/// Exposes nothing.
#[entity]
pub struct Audit {
    pub id: i64,
}

#[derive(SimpleObject)]
#[graphql(crate = "::nest_rs::graphql::async_graphql")]
pub struct Line {
    pub post: Post,
}

fn audit(id: i32) -> Option<Audit> {
    let _ = id;
    None
}

#[resolver]
pub struct PostsResolver;

#[operations]
impl PostsResolver {
    #[query]
    #[public]
    fn answered(&self) -> Post {
        loop {}
    }

    #[query]
    #[public]
    fn listed(&self) -> Vec<Audit> {
        loop {}
    }

    #[query]
    #[public]
    fn as_json(&self) -> Json<Post> {
        loop {}
    }

    #[mutation]
    #[public]
    fn read(&self, _post: Post) -> i32 {
        1
    }
}

#[derive(SimpleObject)]
#[graphql(crate = "::nest_rs::graphql::async_graphql", complex)]
struct Note {
    id: i32,
}

#[resolver]
struct NotesResolver;

#[operations]
impl NotesResolver {
    #[query]
    #[public]
    fn note(&self) -> Note {
        Note { id: 1 }
    }

    #[field_resolver]
    #[graphql(derived(name = "audit", into = "Option<Audit>", with = "audit"))]
    fn audit_id(&self, parent: &Note) -> i32 {
        parent.id
    }
}

fn main() {}
