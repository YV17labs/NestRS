//! What `#[expose]` says that a column makes meaningless, and a derive that would write or read the
//! row itself: each is refused where it is written.

use nest_rs::database::__private::Json;
use nest_rs_orm_macros::entity;
use serde::{Deserialize, Serialize};

#[entity]
#[expose]
pub struct Post {
    #[expose(nullable)]
    pub id: i64,
    #[expose(nullable)]
    pub summary: Option<String>,
    #[expose(input(create))]
    pub title: String,
    #[expose]
    #[expose(nullable)]
    pub body: String,
    #[expose]
    pub received: Json<serde_json::Value>,
    #[expose]
    pub answered: Option<Json<serde_json::Value>>,
    #[cfg_attr(windows, expose)]
    pub notes: String,
}

#[entity]
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
pub struct Audit {
    pub id: i64,
}

#[entity]
#[derive(async_graphql::SimpleObject, async_graphql::InputObject)]
pub struct Note {
    pub id: i64,
}

fn main() {}
