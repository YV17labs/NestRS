//! What `#[expose]` refuses by the type of a field, under an alias as written whole: a document of
//! any shape, and a second relation adding what one before it does.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use nest_rs::database::__private::{BelongsTo, HasMany, HasOne, Json};
use nest_rs_orm_macros::{column_type, entity};
use serde_json::Value;
use serde_json::Value as Anything;

type Received = Json<Anything>;
type Perhaps<T> = Option<T>;

#[column_type(Json<Value>)]
pub struct Payload(Json<Value>);

impl From<Json<Value>> for Payload {
    fn from(kept: Json<Value>) -> Self {
        Self(kept)
    }
}

#[entity]
pub struct Event {
    #[expose]
    pub id: i64,
    /// It goes out nowhere.
    pub kept: Received,
    #[expose]
    pub written_whole: Json<serde_json::Value>,
    #[expose]
    pub aliased: Received,
    #[expose]
    pub perhaps: Perhaps<Received>,
    #[expose(nullable)]
    pub listed: Json<Vec<Anything>>,
    #[expose]
    pub by_name: Json<BTreeMap<String, Value>>,
    #[expose]
    pub by_any_name: Json<HashMap<String, Value>>,
    #[expose]
    pub object: Json<serde_json::Map<String, Value>>,
    #[expose]
    pub in_order: Json<VecDeque<Value>>,
    #[expose]
    pub of_two: Json<[Value; 2]>,
    #[expose]
    pub shared: Json<Arc<Value>>,
    #[expose]
    pub lent: Json<Cow<'static, [Value]>>,
    #[expose]
    pub payload: Payload,
    #[expose]
    pub of_its_shape: Json<Vec<String>>,
}

mod users {
    use nest_rs_orm_macros::entity;

    #[entity]
    pub struct User {
        #[expose]
        pub id: i64,
        pub post_id: i64,
    }
}

type Reader = users::User;

#[entity]
pub struct Post {
    #[expose]
    pub id: i64,
    pub author_id: i64,
    #[expose(embed)]
    pub author: BelongsTo<users::User>,
    pub editor_id: i64,
    #[expose(embed)]
    #[relation(key = editor_id)]
    pub editor: BelongsTo<Reader>,
    #[expose(embed)]
    pub first_reader: HasOne<Reader>,
    #[expose(embed)]
    pub readers: HasMany<Reader>,
}

fn main() {}
