//! [`Writable`] — an entity of a table, and not of a view.

use crate::entity::Entity;

/// An entity of a table, whose rows are walked by their key and locked.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is a view, and this asks for a table",
    label = "its rows are read, and no more",
    note = "name the entity of the table it reads"
)]
pub trait Writable: Entity {}
