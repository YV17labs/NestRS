//! GraphQL's `#[crud]` generates fields, which a `#[controller]` struct cannot
//! answer: refused at the impl block's type, naming HTTP's `#[crud]`.

use std::sync::Arc;

use nest_rs::core::injectable;
use nest_rs::graphql::crud;
use nest_rs::http::controller;
use nest_rs::seaorm::CrudService;

mod note {
    use nest_rs::seaorm::{expose, sea_orm};
    use sea_orm::entity::prelude::*;

    #[expose(name = "Note", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "graphql_crud_on_a_controller_notes")]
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

#[controller(path = "/notes")]
struct NotesController {
    #[inject]
    svc: Arc<NotesService>,
}

#[crud(service = NotesService, ops = [get])]
impl NotesController {}

fn main() {}
