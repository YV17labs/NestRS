//! [`InsertOrExisting`] — an insert, or the live row it meets.

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::engine_error::EngineError;
use crate::entity::Entity;
use crate::insert::Insert;
use crate::insertion::Insertion;
use crate::lease::Lease;
use crate::statement::Statement;
use crate::unique_key::UniqueKey;

/// An insert, or the live row it meets as it stands.
#[must_use = "nothing is written until it runs"]
pub struct InsertOrExisting<E> {
    insert: Insert<E>,
    key: Vec<ColumnName>,
}

impl<E: Entity> InsertOrExisting<E> {
    pub(crate) fn new(insert: Insert<E>, key: impl UniqueKey<E>) -> Self {
        let key = key.columns();
        Self { insert, key }
    }

    /// The statement that inserts it, sent first.
    pub fn statement(self) -> Statement {
        self.insert.unless(&self.key)
    }

    /// Insert it, or read the row it meets.
    pub async fn run(self, lease: &mut Lease) -> Result<Insertion<E>, EngineError> {
        let none = Changeset::default();
        self.insert.run_or(&self.key, none, lease).await
    }
}
