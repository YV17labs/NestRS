use std::any::TypeId;
use std::collections::HashMap;
use std::sync::OnceLock;

use sea_orm::{EntityTrait, IdenStatic, Iterable};

/// One `#[expose(..., timestamps)]` entity, submitted at link time so that a
/// `Repo` write running no hook on a row stamps what the entity's
/// `before_save` would; emitted by the decorator, never by hand.
///
/// Fn pointers, since each value is a call and the entry must be a `static`.
pub struct TimestampsRegistration {
    /// `TypeId::of::<Entity>()`.
    pub entity: fn() -> TypeId,
    /// The `created_at` column's name, as the entity spells it in SQL.
    pub created_at: fn() -> &'static str,
    /// The `updated_at` column's name, or `None` for an append-only entity.
    pub updated_at: fn() -> Option<&'static str>,
}

inventory::collect!(TimestampsRegistration);

/// A registration's `created_at` and `updated_at` names.
type Stamped = (&'static str, Option<&'static str>);

/// Every registered entity's stamped columns, read once from the inventory.
fn registry() -> &'static HashMap<TypeId, Stamped> {
    static REGISTRY: OnceLock<HashMap<TypeId, Stamped>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        inventory::iter::<TimestampsRegistration>
            .into_iter()
            .map(|entry| {
                (
                    (entry.entity)(),
                    ((entry.created_at)(), (entry.updated_at)()),
                )
            })
            .collect()
    })
}

/// `E`'s `created_at` column when `E` is declared `timestamps`, else `None`.
pub(crate) fn created_at_column<E: EntityTrait>() -> Option<E::Column> {
    column_named::<E>(registry().get(&TypeId::of::<E>())?.0)
}

/// `E`'s `updated_at` column when `E` is declared `timestamps` and has one,
/// else `None`.
pub(crate) fn updated_at_column<E: EntityTrait>() -> Option<E::Column> {
    column_named::<E>(registry().get(&TypeId::of::<E>())?.1?)
}

fn column_named<E: EntityTrait>(name: &str) -> Option<E::Column> {
    E::Column::iter().find(|column| column.as_str() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    mod ledger {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "ledger_lines")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub created_at: DateTimeWithTimeZone,
            pub updated_at: DateTimeWithTimeZone,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod memo {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "memos")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub created_at: DateTimeWithTimeZone,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod gadget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "gadgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub created_at: DateTimeWithTimeZone,
            pub updated_at: DateTimeWithTimeZone,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    // The shapes `#[expose(timestamps)]` submits, with and without `updated_at`.
    inventory::submit! {
        TimestampsRegistration {
            entity: || TypeId::of::<ledger::Entity>(),
            created_at: || ledger::Column::CreatedAt.as_str(),
            updated_at: || Some(ledger::Column::UpdatedAt.as_str()),
        }
    }

    inventory::submit! {
        TimestampsRegistration {
            entity: || TypeId::of::<memo::Entity>(),
            created_at: || memo::Column::CreatedAt.as_str(),
            updated_at: || None,
        }
    }

    #[test]
    fn a_registered_entity_answers_both_columns_it_stamps() {
        assert_eq!(
            created_at_column::<ledger::Entity>().map(|c| c.as_str()),
            Some(ledger::Column::CreatedAt.as_str())
        );
        assert_eq!(
            updated_at_column::<ledger::Entity>().map(|c| c.as_str()),
            Some(ledger::Column::UpdatedAt.as_str())
        );
    }

    #[test]
    fn an_append_only_entity_answers_no_updated_at() {
        assert_eq!(
            created_at_column::<memo::Entity>().map(|c| c.as_str()),
            Some(memo::Column::CreatedAt.as_str())
        );
        assert!(updated_at_column::<memo::Entity>().is_none());
    }

    #[test]
    fn an_entity_with_no_registration_answers_none() {
        assert!(created_at_column::<gadget::Entity>().is_none());
        assert!(updated_at_column::<gadget::Entity>().is_none());
    }
}
