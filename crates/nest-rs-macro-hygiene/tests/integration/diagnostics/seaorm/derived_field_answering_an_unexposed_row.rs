//! A field derived off another's answer says what crosses a wire, as the field it
//! is written on does.

mod secret {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel, async_graphql::SimpleObject)]
    #[graphql(name = "Secret")]
    #[sea_orm(table_name = "secrets")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub password_hash: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use nest_rs::graphql::async_graphql::SimpleObject;
use nest_rs::graphql::{operations, resolver};

#[derive(SimpleObject)]
#[graphql(crate = "::nest_rs::graphql::async_graphql", complex)]
struct Note {
    id: i32,
}

fn whole(id: i32) -> Option<secret::Model> {
    let _ = id;
    None
}

#[resolver]
struct NoteResolver;

#[operations]
impl NoteResolver {
    #[query]
    #[public]
    async fn note(&self) -> Note {
        Note { id: 1 }
    }

    #[field_resolver]
    #[graphql(derived(name = "owner", into = "Option<secret::Model>", with = "whole"))]
    async fn owner_id(&self, parent: &Note) -> i32 {
        parent.id
    }
}

fn main() {}
