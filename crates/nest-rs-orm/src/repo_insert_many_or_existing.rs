//! [`RepoInsertManyOrExisting`] — an insert of many rows, or the live ones they meet.

use std::pin::Pin;

use nest_rs_authz::Action;
use nest_rs_database::__private::{Changeset, ColumnName, Entity, Granted, Statement, UniqueKey};

use crate::error::RepoError;
use crate::insertion::Insertion;
use crate::repo_insert_many::{Meets, RepoInsertMany};
use crate::repo_scope::RepoScope;

/// An insert of many rows, or the live one that each meets as it stands, answered in the order given.
/// Of several giving one key, the first may be inserted, and the others are that same row. One its
/// caller may not read is met as [`RepoInsertOrExisting`] says.
///
/// Rows are sent in the order of their keys, so that two calls never wait for each other in a circle
/// where the rows of each say the same columns.
///
/// [`RepoInsertOrExisting`]: crate::repo_insert_or_existing::RepoInsertOrExisting
#[must_use = "nothing is written until it is awaited"]
pub struct RepoInsertManyOrExisting<E, W = Granted> {
    insert: RepoInsertMany<E, W>,
    meets: Meets,
}

impl<E: Entity, W> RepoInsertManyOrExisting<E, W> {
    pub(crate) fn new(insert: RepoInsertMany<E, W>, key: impl UniqueKey<E>) -> Self {
        Self::met_by(insert, key.columns())
    }

    /// `rows`, each filled by its caller, or the live ones holding what they give `key`.
    pub(crate) fn of(scope: RepoScope, key: Vec<ColumnName>, rows: Vec<Changeset>) -> Self {
        Self::met_by(RepoInsertMany::given(scope, rows), key)
    }

    fn met_by(insert: RepoInsertMany<E, W>, key: Vec<ColumnName>) -> Self {
        let meets = Meets {
            key,
            action: Action::Read,
            said: None,
        };
        Self { insert, meets }
    }

    /// The statements it sends where no row is written, for a test to read.
    #[doc(hidden)]
    pub fn statements(self) -> Result<Vec<Statement>, RepoError> {
        self.insert.sending(Some(self.meets))
    }

    async fn run(self) -> Result<Vec<Insertion<E>>, RepoError> {
        let rows = self.insert.meeting(Some(self.meets)).await?;
        let answer = |(row, new)| match new {
            true => Insertion::New(row),
            false => Insertion::Existing(row),
        };
        Ok(rows.into_iter().map(answer).collect())
    }
}

impl<E: Entity, W: 'static> IntoFuture for RepoInsertManyOrExisting<E, W> {
    type Output = Result<Vec<Insertion<E>>, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
