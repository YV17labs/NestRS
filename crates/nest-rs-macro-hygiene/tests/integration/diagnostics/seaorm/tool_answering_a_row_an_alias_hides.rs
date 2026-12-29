//! A tool's answer behind an alias is opened, as a route's is.

mod secret {
    use sea_orm::entity::prelude::*;

    #[derive(
        Clone,
        Debug,
        PartialEq,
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

use nest_rs::mcp::{Json, McpError, mcp, tools};

type Answer = Result<Json<Vec<secret::Model>>, McpError>;

#[mcp(path = "/secrets")]
#[derive(Clone, Default)]
pub struct SecretsTools;

#[tools]
impl SecretsTools {
    #[tool(description = "Answers a row")]
    #[public]
    fn all(&self) -> Answer {
        loop {}
    }
}

fn main() {}
