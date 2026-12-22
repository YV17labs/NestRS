//! HTTP's `#[routes]` and `#[crud]` on a struct no `#[controller]` decorates: one
//! error for the block, at the type it names, and none at the module listing the
//! struct, whatever the block declares: no route, or one a `#[cfg]` compiles out. On
//! one another decorator registers, `#[injectable]` or `#[mcp]`, rustc adds its own
//! `E0119`: two decorators each register it, which only coherence sees.

use nest_rs::core::{injectable, module};
use nest_rs::http::{crud, routes};
use nest_rs::mcp::{mcp, tools};
use nest_rs::seaorm::CrudService;

mod note {
    use nest_rs::seaorm::{expose, sea_orm};
    use sea_orm::entity::prelude::*;

    #[expose(name = "Note")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "routes_on_a_struct_of_no_edge_notes")]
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

struct BareController;

#[routes]
impl BareController {
    #[get("/")]
    #[public]
    async fn list(&self) -> &'static str {
        "notes"
    }
}

struct BareCrudController;

#[crud(service = NotesService)]
impl BareCrudController {}

struct EmptyController;

#[routes]
impl EmptyController {}

struct CompiledOutController;

#[routes]
impl CompiledOutController {
    #[cfg(any())]
    #[get("/")]
    #[public]
    async fn list(&self) -> &'static str {
        "notes"
    }
}

#[injectable]
#[derive(Default)]
struct InjectableController;

#[routes]
impl InjectableController {
    #[get("/")]
    #[public]
    async fn list(&self) -> &'static str {
        "notes"
    }
}

#[mcp(path = "/mcp/notes")]
struct NotesTools;

#[tools]
impl NotesTools {
    /// Says it is there.
    #[tool]
    #[public]
    async fn ping(&self) -> Result<String, std::convert::Infallible> {
        Ok("pong".to_owned())
    }
}

#[crud(service = NotesService)]
impl NotesTools {}

#[module(providers = [
    BareController,
    BareCrudController,
    EmptyController,
    CompiledOutController,
    InjectableController,
    NotesTools,
])]
struct NotesModule;

fn main() {}
