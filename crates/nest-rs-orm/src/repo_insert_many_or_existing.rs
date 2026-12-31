//! [`RepoInsertManyOrExisting`] — an insert of many rows, or the live ones they meet.

use std::pin::Pin;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Changeset, ColumnName, EngineError, Entity, Granted, LinksOf, Statement, UniqueKey,
};

use crate::error::RepoError;
use crate::insertion::Insertion;
use crate::repo_insert_many::{Meets, RepoInsertMany};
use crate::repo_scope::RepoScope;
use crate::repo_write::RepoWrite;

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
    /// Asked of no row as of many.
    writable: Result<(), EngineError>,
}

impl<E: Entity, W> RepoInsertManyOrExisting<E, W> {
    pub(crate) fn new(insert: RepoInsertMany<E, W>, key: impl UniqueKey<E>) -> Self {
        Self::by(insert, key.columns(), false)
    }

    /// The same by the columns `key`, which are the entity's key or one of its unique indexes: `once`
    /// is whether two rows of the call may not say one.
    pub(crate) fn by(insert: RepoInsertMany<E, W>, key: Vec<ColumnName>, once: bool) -> Self {
        let meets = Meets {
            key,
            once,
            action: Action::Read,
            said: None,
        };
        Self {
            insert,
            meets,
            writable: Ok(()),
        }
    }

    /// `rows`, which `links` gave, or the live links that hold what tells each from another.
    pub(crate) fn of(scope: RepoScope, links: &LinksOf, rows: Vec<Changeset>) -> Self {
        let meets = Meets {
            key: links.key(),
            once: false,
            action: Action::Read,
            said: None,
        };
        Self {
            insert: RepoInsertMany::given(scope, rows),
            meets,
            writable: links.writable(),
        }
    }

    /// The statements it sends where no row is written, for a test to read.
    #[doc(hidden)]
    pub fn statements(self) -> Result<Vec<Statement>, RepoError> {
        self.writable?;
        self.insert.sending(Some(self.meets))
    }

    async fn run(self) -> Result<Vec<Insertion<E>>, RepoError> {
        if let Err(why) = self.writable {
            return RepoWrite::begin().await?.ended(Err(why.into()));
        }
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
