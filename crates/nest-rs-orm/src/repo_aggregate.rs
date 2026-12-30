//! [`RepoAggregate`] — what the rows of a select add up to.

use std::pin::Pin;

use nest_rs_database::__private::{Criteria, ReadAs, RowFilter, Statement, UnitTurn};

use crate::error::RepoError;
use crate::repo_rows::RepoRows;

/// What the rows a select asks for add up to, once it is awaited: how many they are, whether there
/// is one, or a value computed of them all.
#[must_use = "nothing is read until it is awaited"]
pub struct RepoAggregate<V> {
    rows: RepoRows,
    /// What is computed of them: whether there is one, where nothing is said.
    asked: Option<Criteria>,
    /// What it is of no row, where that is known without asking.
    none: Option<V>,
    read: ReadAs<V>,
}

impl RepoAggregate<u64> {
    pub(crate) fn count(rows: RepoRows) -> Self {
        Self {
            rows,
            asked: Some(Criteria::counting()),
            none: Some(0),
            read: ReadAs::new(|row| Ok(row.read::<i64>()?.unsigned_abs())),
        }
    }
}

impl RepoAggregate<bool> {
    pub(crate) fn exists(rows: RepoRows) -> Self {
        Self {
            rows,
            asked: None,
            none: Some(false),
            read: ReadAs::new(|row| row.read()),
        }
    }
}

impl<V: Send + 'static> RepoAggregate<V> {
    /// What `asked` computes of `rows`, which the server alone tells of no row.
    pub(crate) fn of(rows: RepoRows, asked: Criteria, read: ReadAs<V>) -> Self {
        Self {
            rows,
            asked: Some(asked),
            none: None,
            read,
        }
    }

    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Statement, RepoError> {
        let filter = self.filtered()?;
        Ok(self.sent(filter).0)
    }

    fn filtered(&self) -> Result<RowFilter, RepoError> {
        self.rows.filtered(self.asked.as_ref())
    }

    fn sent(self, filter: RowFilter) -> (Statement, ReadAs<V>) {
        let RepoRows { entity, asked, .. } = self.rows;
        let statement = match self.asked {
            Some(groups) => Statement::groups(entity, filter, asked, groups),
            None => Statement::exists(entity, filter, asked),
        };
        (statement, self.read)
    }

    async fn run(mut self) -> Result<V, RepoError> {
        let mut turn = UnitTurn::to_read().await?;
        let filter = self.filtered()?;
        if filter.is_never()
            && let Some(none) = self.none.take()
        {
            return Ok(none);
        }
        let (statement, read) = self.sent(filter);
        let lease = turn.lease().await?;
        Ok(lease.computed(statement, |row| read.read(row)).await?)
    }
}

impl<V: Send + 'static> IntoFuture for RepoAggregate<V> {
    type Output = Result<V, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
