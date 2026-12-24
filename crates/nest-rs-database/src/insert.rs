//! [`Insert`] — one row written, by a struct holding what no one else gives.

use std::marker::PhantomData;

use crate::changeset::Changeset;
use crate::engine_error::EngineError;
use crate::entity::Entity;
use crate::lease::Lease;
use crate::settable::Settable;
use crate::statement::Statement;
use crate::table;

/// The row an insert takes, which `#[entity]` makes beside the entity: `NewPost` of `Post`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no row to insert",
    label = "a struct of the columns nobody else gives",
    note = "write `NewPost {{ title, body }}`, the struct `#[entity]` makes beside `Post`; `NewPost::from(post)` copies a row"
)]
pub trait Insertable {
    /// What it becomes a row of.
    type Entity: Entity;

    /// Set each of its columns in `changes`.
    fn write(self, changes: &mut Changeset);
}

/// One row of `E` to insert: what its caller gives, its key, its dates and its defaults beside
/// it. It answers the row as the database keeps it.
#[must_use = "nothing is written until it runs"]
pub struct Insert<E> {
    /// What its caller gives.
    changes: Changeset,
    of: PhantomData<fn() -> E>,
}

impl<E: Entity> Insert<E> {
    /// `new`, whoever asks: what a caller may insert comes with `Repo`.
    pub fn unscoped(new: impl Insertable<Entity = E>) -> Self {
        let mut changes = Changeset::default();
        new.write(&mut changes);
        Self {
            changes,
            of: PhantomData,
        }
    }

    /// `what`, a column or a group whole, becomes `value`, whatever was said of it before: the
    /// key and the dates among them.
    pub fn set<V, S>(self, what: impl Settable<E, (), V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, (), V, S>, value: Option<V>) -> Self {
        self.changes.set_if_some(what, value);
        self
    }

    /// The whole row: what fills a column by itself, then what the caller gives.
    fn row(self) -> Changeset {
        let (entity, mut row) = (E::info(), Changeset::default());
        row.stamp(
            entity,
            entity.created_at.into_iter().chain(entity.updated_at),
        );
        E::fill(&mut row);
        row.put_all(self.changes);
        row
    }

    /// The statement that inserts it.
    pub fn statement(self) -> Statement {
        table::insert(E::info(), self.row())
    }

    /// Insert it.
    pub async fn run(self, lease: &mut Lease) -> Result<E, EngineError> {
        lease.row(&self.statement()).await
    }
}
