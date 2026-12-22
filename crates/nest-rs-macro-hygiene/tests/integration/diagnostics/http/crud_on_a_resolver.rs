//! HTTP's `#[crud]` and `#[routes]` generate routes, which a `#[resolver]` struct
//! cannot mount: each refused at the impl block's type, naming GraphQL's `#[crud]`.
//! It is the block's one error over a service offering no write, which the struct
//! does not inject: both are asked of a controller alone.

use nest_rs::core::injectable;
use nest_rs::graphql::resolver;
use nest_rs::http::{crud, routes};
use nest_rs::seaorm::CrudService;

mod note {
    use nest_rs::seaorm::{expose, sea_orm};
    use sea_orm::entity::prelude::*;

    #[expose(name = "Note", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "http_crud_on_a_resolver_notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[injectable]
#[derive(Default)]
struct NotesService;

impl CrudService for NotesService {
    type Entity = note::Entity;
}

#[resolver]
struct NotesResolver;

#[crud(service = NotesService)]
impl NotesResolver {}

#[resolver]
struct EmptyResolver;

#[routes]
impl EmptyResolver {}

fn main() {}
