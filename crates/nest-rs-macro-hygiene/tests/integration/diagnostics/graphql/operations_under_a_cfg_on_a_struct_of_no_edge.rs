//! An operation this build compiles, whatever `#[cfg]` it is under, asks its block's
//! struct to be a `#[resolver]`: the block's one error, for `#[operations]` as for a
//! `#[crud]` whose operations are all written by hand.

use nest_rs::core::{injectable, module};
use nest_rs::graphql::{crud, operations};
use nest_rs::seaorm::{Creatable, CrudService};

mod note {
    use nest_rs::seaorm::{expose, sea_orm};
    use sea_orm::entity::prelude::*;

    #[expose(name = "Note", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "operations_under_a_cfg_notes")]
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

struct HandWrittenResolver;

#[crud(service = NotesService, ops = [create])]
impl HandWrittenResolver {
    #[cfg(all())]
    #[mutation]
    #[public]
    async fn create_hand_written(&self) -> i32 {
        1
    }
}

#[module(providers = [GatedResolver, AttributedResolver, HandWrittenResolver])]
struct NotesModule;

fn main() {}
