//! A field's answer is opened as a route's is, whichever list async-graphql writes.

mod secret {
    use sea_orm::entity::prelude::*;

    #[derive(
        Clone,
        Debug,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        DeriveEntityModel,
        async_graphql::SimpleObject,
    )]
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

use std::collections::{BTreeSet, HashSet, LinkedList};

use nest_rs::graphql::{operations, resolver};

type Sorted = BTreeSet<secret::Model>;

type Hashed = HashSet<secret::Model>;

type Linked = LinkedList<secret::Model>;

#[resolver]
pub struct SecretsResolver;

#[operations]
impl SecretsResolver {
    #[query]
    #[public]
    fn sorted(&self) -> Sorted {
        loop {}
    }

    #[query]
    #[public]
    fn hashed(&self) -> Hashed {
        loop {}
    }

    #[query]
    #[public]
    fn linked(&self) -> Linked {
        loop {}
    }
}

fn main() {}
