//! A field's answer behind an alias is opened, as a route's is: a list, the field derived off
//! another's answer, and each item of a stream.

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
use nest_rs::graphql::async_graphql::connection::Connection;
use nest_rs::graphql::async_graphql::futures_util::stream::BoxStream;
use nest_rs::graphql::{operations, resolver};

type Rows = Vec<secret::Model>;

type Page = Connection<usize, secret::Model>;

type RowStream = BoxStream<'static, secret::Model>;

#[derive(SimpleObject)]
#[graphql(crate = "::nest_rs::graphql::async_graphql", complex)]
struct Note {
    id: i32,
}

fn all(id: i32) -> Rows {
    let _ = id;
    Vec::new()
}

#[resolver]
pub struct SecretsResolver;

#[operations]
impl SecretsResolver {
    #[query]
    #[public]
    fn secrets(&self) -> Rows {
        loop {}
    }

    #[query]
    #[public]
    fn page(&self) -> Page {
        loop {}
    }

    #[subscription]
    #[public]
    async fn written(&self) -> RowStream {
        loop {}
    }

    #[query]
    #[public]
    async fn note(&self) -> Note {
        Note { id: 1 }
    }

    #[field_resolver]
    #[graphql(derived(name = "owners", into = "Rows", with = "all"))]
    async fn owner_id(&self, parent: &Note) -> i32 {
        parent.id
    }
}

fn main() {}
