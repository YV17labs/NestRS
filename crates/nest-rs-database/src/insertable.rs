//! [`Insertable`] — the row an insert takes.

use crate::changeset::Changeset;
use crate::entity::Entity;

/// The row an insert takes, which `#[entity]` makes beside the entity: `NewPost` of `Post`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no row to insert",
    label = "a struct of the columns nobody else gives",
    note = "write `NewPost {{ title, body }}`, the struct `#[entity]` makes beside `Post`; `NewPost::from(post)` copies a row",
    note = "what one row says goes after it: `Repo::<Post>::insert(new).set(Post::position, 1)`"
)]
pub trait Insertable {
    /// What it becomes a row of.
    type Entity: Entity;

    /// Set each of its columns in `changes`.
    fn write(self, changes: &mut Changeset);
}
