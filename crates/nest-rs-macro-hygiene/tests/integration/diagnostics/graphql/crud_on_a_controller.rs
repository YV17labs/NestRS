//! GraphQL's `#[crud]` and `#[operations]` generate fields, which a
//! `#[controller]` struct cannot answer: each refused at the impl block's type,
//! beside an `api` only HTTP's `#[crud]` reads and over a block declaring no
//! operation as over any other. It is the block's one error over an entity no
//! `graphql` key exposes: what a field answers and takes is asked of a resolver's
//! service alone.

use std::sync::Arc;

use nest_rs::core::injectable;
use nest_rs::graphql::{crud, operations};
use nest_rs::http::controller;
use nest_rs::seaorm::{Creatable, CrudService, Deletable, Updatable};

mod note {
    use nest_rs::seaorm::{expose, sea_orm};
    use sea_orm::entity::prelude::*;

    #[expose(name = "Note")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "graphql_crud_on_a_controller_notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose(input(create, update))]
        pub title: String,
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

impl Creatable for NotesService {
    type Create = note::CreateNote;
}

impl Updatable for NotesService {
    type Update = note::UpdateNote;
}

impl Deletable for NotesService {}

#[controller(path = "/notes")]
struct NotesController {
    #[inject]
    svc: Arc<NotesService>,
}

#[crud(service = NotesService)]
impl NotesController {}

#[controller(path = "/documented-notes")]
struct DocumentedNotesController {
    #[inject]
    svc: Arc<NotesService>,
}

#[crud(
    service = NotesService,
    ops = [get],
    api(get(summary = "Read a note"), create(summary = "Write a note"))
)]
impl DocumentedNotesController {}

#[controller(path = "/empty")]
struct EmptyController;

#[operations]
impl EmptyController {}

fn main() {}
