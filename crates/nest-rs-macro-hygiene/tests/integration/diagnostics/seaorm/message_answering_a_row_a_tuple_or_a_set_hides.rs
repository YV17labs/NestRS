//! A message's reply is opened as a route's answer is, every member of a tuple included.

mod secret {
    use sea_orm::entity::prelude::*;

    #[derive(
        Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, DeriveEntityModel, serde::Serialize,
    )]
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

use std::collections::{BTreeSet, BinaryHeap, HashSet, LinkedList};

use nest_rs::ws::{gateway, messages};

type Counted = (Vec<secret::Model>, u64);

type Sorted = BTreeSet<secret::Model>;

type Hashed = HashSet<secret::Model>;

type Linked = LinkedList<secret::Model>;

type Heap = BinaryHeap<secret::Model>;

#[gateway(path = "/secrets")]
pub struct SecretsGateway;

#[messages]
impl SecretsGateway {
    #[subscribe_message("secret.counted")]
    #[public]
    async fn counted(&self) -> Counted {
        loop {}
    }

    #[subscribe_message("secret.sorted")]
    #[public]
    async fn sorted(&self) -> Sorted {
        loop {}
    }

    #[subscribe_message("secret.hashed")]
    #[public]
    async fn hashed(&self) -> Hashed {
        loop {}
    }

    #[subscribe_message("secret.linked")]
    #[public]
    async fn linked(&self) -> Linked {
        loop {}
    }

    #[subscribe_message("secret.heap")]
    #[public]
    async fn heap(&self) -> Heap {
        loop {}
    }
}

fn main() {}
