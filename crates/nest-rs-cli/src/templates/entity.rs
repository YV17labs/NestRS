//! **Entity** template — one `#[expose]`d SeaORM entity, what `g resource` and
//! `g entity` both write.
//!
//! It names no `service`: the key goes beside `graphql`, and `g graphql` writes
//! both on the entity the port's service names. It names no `super::` path
//! either, so it compiles at `entity.rs` or in `entities/`; `nestrs g migration
//! create_<name>` reads its columns off it.

pub(crate) const ENTITY: &str = r#"use nest_rs::seaorm::expose;
use sea_orm::entity::prelude::*;

// `soft_delete` + `timestamps` match the three columns this table's migration
// creates, and the `users/` exemplar. `soft_delete` makes DELETE stamp
// `deleted_at` and hides a stamped row from `Repo`'s reads; drop it for a
// resource that should really erase rows. `timestamps` emits the
// `ActiveModelBehavior`, so the resource must not also write an empty one.
#[expose(name = "{{entity}}", soft_delete, timestamps)]
#[sea_orm::model]
#[derive(Clone, Debug, DeriveEntityModel)]
#[sea_orm(table_name = "{{table}}")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    #[expose]
    pub id: Uuid,
{{columns}}    #[expose]
    pub created_at: DateTimeWithTimeZone,
    #[expose]
    pub updated_at: DateTimeWithTimeZone,
    pub deleted_at: Option<DateTimeWithTimeZone>,
}
"#;

/// The types [`ENTITY`] gives a port re-exporting it whole: `#[expose]`'s three, SeaORM's
/// `Entity`, and those `EntityTrait` names beside it.
pub(crate) const TYPES: [&str; 11] = [
    "{{entity}}",
    "{{create_op}}",
    "{{update_op}}",
    "Entity",
    "Model",
    "ModelEx",
    "ActiveModel",
    "ActiveModelEx",
    "Column",
    "PrimaryKey",
    "Relation",
];

/// The index of a module that owns several entities, written only where the port declares
/// it and its file is gone.
pub(crate) const ENTITIES_MOD: &str = r#"pub mod {{stem}};
"#;
