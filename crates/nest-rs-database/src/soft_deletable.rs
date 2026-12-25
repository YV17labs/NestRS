//! [`SoftDeletable`] — an entity whose deleted rows stay.

use crate::entity::Entity;

/// An entity whose deleted rows stay, `deleted_at` saying since when.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no `deleted_at`: a deleted row of it is gone",
    label = "nothing stays of a row deleted",
    note = "write `deleted_at: Option<Timestamp>` in it to keep its deleted rows, or erase one with `delete`"
)]
pub trait SoftDeletable: Entity {}
