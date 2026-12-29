//! Every member of a tuple is opened, and every container serde writes.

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
        serde::Serialize,
        nest_rs::http::schemars::JsonSchema,
    )]
    #[schemars(crate = "nest_rs::http::schemars")]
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

use nest_rs::http::{Json, controller, routes};

type Counted = (Vec<secret::Model>, u64);

type Sorted = BTreeSet<secret::Model>;

type Hashed = HashSet<secret::Model>;

type Linked = LinkedList<secret::Model>;

type Heap = BinaryHeap<secret::Model>;

#[controller(path = "/secrets")]
pub struct SecretsController;

#[routes]
impl SecretsController {
    #[get("/counted")]
    #[public]
    fn counted(&self) -> Json<Counted> {
        loop {}
    }

    #[get("/sorted")]
    #[public]
    fn sorted(&self) -> Json<Sorted> {
        loop {}
    }

    #[get("/hashed")]
    #[public]
    fn hashed(&self) -> Json<Hashed> {
        loop {}
    }

    #[get("/linked")]
    #[public]
    fn linked(&self) -> Json<Linked> {
        loop {}
    }

    #[get("/heap")]
    #[public]
    fn heap(&self) -> Json<Heap> {
        loop {}
    }
}

fn main() {}
