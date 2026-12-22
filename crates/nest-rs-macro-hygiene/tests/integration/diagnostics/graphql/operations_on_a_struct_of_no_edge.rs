//! GraphQL's `#[operations]` and `#[crud]` on a struct no `#[resolver]` decorates: one
//! error for the block, at the type it names, and none at the module listing the
//! struct, whatever the block declares: no operation, or ones a `#[cfg]` keeps or
//! compiles out. On one another decorator registers, `#[injectable]` or `#[mcp]`,
//! rustc adds its own `E0119`: two decorators each register it, which only
//! coherence sees.

use nest_rs::core::{injectable, module};
use nest_rs::graphql::async_graphql::SimpleObject;
use nest_rs::graphql::async_graphql::futures_util::stream::{self, Stream};
use nest_rs::graphql::{crud, operations};
use nest_rs::mcp::{mcp, tools};
use nest_rs::seaorm::{Creatable, CrudService};

mod note {
    use nest_rs::seaorm::{expose, sea_orm};
    use sea_orm::entity::prelude::*;

    #[expose(name = "Note", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "operations_on_a_struct_of_no_edge_notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        #[expose]
        pub id: Uuid,
        #[expose(input(create))]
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

#[derive(SimpleObject)]
#[graphql(complex)]
struct Title {
    text: String,
}

struct BareResolver;

#[operations]
impl BareResolver {
    #[query]
    #[public]
    async fn bare(&self) -> i32 {
        1
    }

    #[subscription]
    #[public]
    async fn ticks(&self) -> impl Stream<Item = i32> {
        stream::empty()
    }

    #[field_resolver]
    async fn length(&self, parent: &Title) -> i32 {
        1
    }
}

struct BareCrudResolver;

#[crud(service = NotesService)]
impl BareCrudResolver {}

struct EmptyResolver;

#[operations]
impl EmptyResolver {}

struct GatedResolver;

#[operations]
impl GatedResolver {
    #[cfg(all())]
    #[query]
    #[public]
    async fn gated(&self) -> i32 {
        1
    }

    #[cfg(any())]
    #[mutation]
    #[public]
    async fn compiled_out(&self) -> i32 {
        1
    }
}

struct AttributedResolver;

#[operations]
impl AttributedResolver {
    #[cfg_attr(all(), cfg(all()), cfg(not(any())))]
    #[query]
    #[public]
    async fn attributed(&self) -> i32 {
        1
    }
}

struct CompiledOutResolver;

#[operations]
impl CompiledOutResolver {
    #[cfg(any())]
    #[query]
    #[public]
    async fn compiled_out(&self) -> i32 {
        1
    }
}

struct HandWrittenResolver;

#[crud(service = NotesService, ops = [create])]
impl HandWrittenResolver {
    #[cfg(any())]
    #[mutation]
    #[public]
    async fn create_hand_written(&self) -> i32 {
        1
    }
}

#[injectable]
#[derive(Default)]
struct InjectableResolver;

#[operations]
impl InjectableResolver {
    #[mutation]
    #[public]
    async fn injectable(&self) -> i32 {
        1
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
    BareResolver,
    BareCrudResolver,
    EmptyResolver,
    GatedResolver,
    AttributedResolver,
    CompiledOutResolver,
    HandWrittenResolver,
    InjectableResolver,
    NotesTools,
])]
struct NotesModule;

fn main() {}
