//! [`RepoInsertOrExisting`] — an insert, or the live row it meets.

use std::pin::Pin;

use nest_rs_authz::Action;
use nest_rs_database::__private::{ColumnName, Entity, Statement, UniqueKey};

use crate::error::RepoError;
use crate::insertion::Insertion;
use crate::repo_insert::{Granted, RepoInsert};

/// An insert, or the live row it meets as it stands. A row its caller may not read is met as a
/// plain insert meets it, by the unique key it breaks. Where rows let go of the key as fast as they
/// are met, it answers [`RepoError::SerializationFailure`], which another run may pass.
#[must_use = "nothing is written until it is awaited"]
pub struct RepoInsertOrExisting<E, W = Granted> {
    insert: RepoInsert<E, W>,
    key: Vec<ColumnName>,
}

impl<E: Entity, W> RepoInsertOrExisting<E, W> {
    pub(crate) fn new(insert: RepoInsert<E, W>, key: impl UniqueKey<E>) -> Self {
        let key = key.columns();
        Self { insert, key }
    }

    /// The statement that inserts it, sent first, for a test to read.
    #[doc(hidden)]
    pub fn statement(&self) -> Result<Statement, RepoError> {
        let (allowed, row) = self.insert.row()?;
        let insert = Statement::insert_unless_met(E::info(), allowed, row, &self.key);
        Ok(insert)
    }
}

impl<E: Entity, W: 'static> IntoFuture for RepoInsertOrExisting<E, W> {
    type Output = Result<Insertion<E>, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move { self.insert.run_or_read(&self.key, Action::Read).await })
    }
}
