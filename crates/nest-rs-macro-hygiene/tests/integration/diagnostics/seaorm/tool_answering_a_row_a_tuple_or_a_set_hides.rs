//! A tool's answer is opened as a route's is, every member of a tuple included.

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
        nest_rs::mcp::rmcp::schemars::JsonSchema,
    )]
    #[schemars(crate = "nest_rs::mcp::rmcp::schemars")]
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

use nest_rs::mcp::{Json, McpError, mcp, tools};

type Counted = (Vec<secret::Model>, u64);

type Sorted = BTreeSet<secret::Model>;

type Hashed = HashSet<secret::Model>;

type Linked = LinkedList<secret::Model>;

type Heap = BinaryHeap<secret::Model>;

#[mcp(path = "/secrets")]
#[derive(Clone, Default)]
pub struct SecretsTools;

#[tools]
impl SecretsTools {
    #[tool(description = "Answers a row")]
    #[public]
    fn counted(&self) -> Result<Json<Counted>, McpError> {
        loop {}
    }

    #[tool(description = "Answers a row")]
    #[public]
    fn sorted(&self) -> Result<Json<Sorted>, McpError> {
        loop {}
    }

    #[tool(description = "Answers a row")]
    #[public]
    fn hashed(&self) -> Result<Json<Hashed>, McpError> {
        loop {}
    }

    #[tool(description = "Answers a row")]
    #[public]
    fn linked(&self) -> Result<Json<Linked>, McpError> {
        loop {}
    }

    #[tool(description = "Answers a row")]
    #[public]
    fn heap(&self) -> Result<Json<Heap>, McpError> {
        loop {}
    }
}

fn main() {}
