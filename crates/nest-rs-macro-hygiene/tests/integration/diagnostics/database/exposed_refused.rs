//! What `#[expose]` says that a column makes meaningless, and a derive that would write or read the
//! row itself: each is refused where it is written.

use nest_rs::database::__private::{BelongsTo, HasMany, HasOne, Json};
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

#[entity]
pub struct BlogPost {
    #[expose]
    pub id: i64,
    #[expose(embed)]
    pub title: String,
    pub author_id: i64,
    #[expose]
    pub author: BelongsTo<User>,
    pub editor_id: i64,
    #[expose(embed, nullable)]
    pub editor: BelongsTo<User>,
    pub reviewer_id: i64,
    #[expose(embed)]
    pub reviewer: BelongsTo<User>,
    #[expose(embed)]
    pub first_reader: HasOne<User>,
    #[expose(embed)]
    pub readers: HasMany<User>,
    #[expose(embed = true)]
    pub banned: HasMany<User>,
}

#[entity]
#[expose(complex)]
pub struct Comment {
    #[expose(complexity = 3)]
    pub id: i64,
}

#[entity]
#[expose(graphql)]
pub struct Draft {
    pub id: i64,
}

#[entity]
#[expose(name = "Label")]
pub struct Tag {
    #[expose]
    pub id: i64,
}

#[entity]
#[expose(graphql)]
pub struct Reply {
    #[expose]
    pub id: i64,
    pub author_id: i64,
    #[expose(embed, complexity = 3)]
    pub author: BelongsTo<User>,
}

fn main() {}
