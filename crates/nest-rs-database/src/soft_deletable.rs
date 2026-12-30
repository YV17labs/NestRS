//! [`SoftDeletable`] — an entity whose deleted rows stay, and [`Erased`], one whose are gone.

use crate::entity::Entity;

/// An entity whose deleted rows stay, `deleted_at` saying since when.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no `deleted_at`: a deleted row of it is gone",
    label = "nothing stays of a row deleted",
    note = "write `deleted_at: Option<Timestamp>` in it to keep its deleted rows, or erase one with `delete`"
)]
pub trait SoftDeletable: Entity {}

/// An entity whose deleted rows are gone.
#[diagnostic::on_unimplemented(
    message = "a deleted `{Self}` stays, and what `on_delete = cascade` deletes with it would be gone",
    label = "its deleted rows stay",
    note = "keep the ones that point to it too, by a `deleted_at: Option<Timestamp>` of their own, or say `restrict` or `set_null`"
)]
pub trait Erased: Entity {}
