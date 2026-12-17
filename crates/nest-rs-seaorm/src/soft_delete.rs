use std::any::TypeId;
use std::collections::HashMap;
use std::sync::OnceLock;

use sea_orm::sea_query::Condition;
use sea_orm::{ColumnTrait, EntityTrait, IdenStatic, Iterable};

/// An entity with a nullable `deleted_at` tombstone column, emitted by
/// `#[expose(..., soft_delete)]`, which also registers the entity so that
/// [`Repo`](crate::Repo)'s reads and updates hide its tombstoned rows
/// ([`scope_for`](crate::scope_for)).
///
/// Sealed: only the decorator implements it, since an impl without the
/// registration would leave `Repo` showing tombstones and `Deletable::delete`
/// erasing rows.
///
/// ```compile_fail,E0277
/// use nest_rs_seaorm::SoftDeletable;
/// use nest_rs_seaorm::sea_orm;
/// use sea_orm::entity::prelude::*;
///
/// #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
/// #[sea_orm(table_name = "notes")]
/// pub struct Model {
///     #[sea_orm(primary_key)]
///     pub id: i32,
///     pub deleted_at: Option<DateTimeWithTimeZone>,
/// }
///
/// #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
/// pub enum Relation {}
///
/// impl ActiveModelBehavior for ActiveModel {}
///
/// impl SoftDeletable for Entity {
///     fn deleted_at_column() -> Column {
///         Column::DeletedAt
///     }
/// }
/// ```
pub trait SoftDeletable: EntityTrait + SoftDeleteDeclared {
    /// The nullable tombstone column (`deleted_at`) whose non-null value marks a
    /// row as soft-deleted.
    fn deleted_at_column() -> Self::Column;
}

/// The seal of [`SoftDeletable`]: implemented by the
/// `#[expose(..., soft_delete)]` expansion beside its registration, never by
/// hand.
pub trait SoftDeleteDeclared {}

/// The type a `soft_delete` entity declares `deleted_at` as: the one holding
/// [`now`](crate::now) or no stamp, so the stamp `Repo` sets by its column fits.
/// Named by the decorator's expansion, and implemented for that type alone.
#[diagnostic::on_unimplemented(
    message = "`soft_delete` stamps `deleted_at` with a `DateTimeWithTimeZone` on a delete and leaves it null on a live row: `{Self}` is not `Option<DateTimeWithTimeZone>`",
    label = "declare this column `Option<DateTimeWithTimeZone>`"
)]
pub trait SoftDeleteStamp {
    /// What the expansion names, so a column of another type does not compile.
    const DECLARED: () = ();
}

impl SoftDeleteStamp for Option<sea_orm::prelude::DateTimeWithTimeZone> {}

/// `deleted_at IS NULL` for a [`SoftDeletable`] entity, table-qualified: the
/// condition [`scope_for`](crate::scope_for) adds, for a query built without it:
/// on [`Repo::with_tombstones`](crate::Repo::with_tombstones), under a delete's
/// scope or outside `Repo`.
pub fn live_condition<E: SoftDeletable>() -> Condition {
    Condition::all().add(E::deleted_at_column().is_null())
}

/// One `#[expose(..., soft_delete)]` entity, submitted at link time so that
/// `Repo` can tell a soft-deletable entity without naming its trait; emitted
/// by the decorator, never by hand.
///
/// Fn pointers, since each value is a call and the entry must be a `static`.
pub struct SoftDeleteRegistration {
    /// `TypeId::of::<Entity>()`.
    pub entity: fn() -> TypeId,
    /// The tombstone column's name, as the entity's
    /// [`SoftDeletable::deleted_at_column`] spells it in SQL.
    pub column: fn() -> &'static str,
}

inventory::collect!(SoftDeleteRegistration);

/// Every registered entity's tombstone column, read once from the inventory.
fn registry() -> &'static HashMap<TypeId, &'static str> {
    static REGISTRY: OnceLock<HashMap<TypeId, &'static str>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        inventory::iter::<SoftDeleteRegistration>
            .into_iter()
            .map(|entry| ((entry.entity)(), (entry.column)()))
            .collect()
    })
}

/// `E`'s tombstone column when `E` is declared `soft_delete`, else `None`.
pub(crate) fn tombstone_column<E: EntityTrait>() -> Option<E::Column> {
    let name = *registry().get(&TypeId::of::<E>())?;
    E::Column::iter().find(|column| column.as_str() == name)
}

/// The condition hiding `E`'s tombstoned rows, or `None` when `E` keeps none.
pub(crate) fn live_condition_of<E: EntityTrait>() -> Option<Condition> {
    tombstone_column::<E>().map(|column| Condition::all().add(column.is_null()))
}
