//! `soft_delete` keeps `deleted_at` for a delete, which alone writes it: an
//! update input carrying it would declare a field `Repo::update` refuses.

use nest_rs::seaorm::expose;
use sea_orm::entity::prelude::*;

#[expose(name = "Thing", service = ThingsService, soft_delete)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "things")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    #[expose]
    pub id: Uuid,
    #[expose(input(create, update))]
    pub deleted_at: Option<DateTimeWithTimeZone>,
}

fn main() {}
