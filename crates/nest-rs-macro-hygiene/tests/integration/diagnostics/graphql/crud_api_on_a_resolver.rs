//! `api(…)` documents the routes `#[crud]` generates on a controller; a
//! resolver serves no OpenAPI operation, so the key is refused there by name,
//! and alone, whichever operations it documents.

use std::sync::Arc;

use nest_rs::core::injectable;
use nest_rs::graphql::{crud, resolver};
use nest_rs::seaorm::CrudService;

mod org {
    use nest_rs::seaorm::{expose, sea_orm};
    use sea_orm::entity::prelude::*;

    #[expose(name = "Org", graphql)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "crud_api_on_a_resolver_orgs")]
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
struct OrgsService;

impl CrudService for OrgsService {
    type Entity = org::Entity;
}

#[resolver]
struct OrgsResolver {
    #[inject]
    svc: Arc<OrgsService>,
}

#[crud(
    service = OrgsService,
    ops = [get],
    api(get(summary = "Get an org by id"), create(summary = "Create an org"))
)]
impl OrgsResolver {}

fn main() {}
