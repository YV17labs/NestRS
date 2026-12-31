//! [`RepoAggregate`] — what the rows of a select add up to.

use std::pin::Pin;

use nest_rs_database::__private::{
    Compared, Criteria, Expr, OneValue, ReadAs, RowReader, Statement, UnitTurn,
};

use crate::error::RepoError;
use crate::repo_rows::{RepoRows, Told};

/// What the rows a select asks for add up to, once it is awaited: how many they are, whether there
/// is one, or a value computed of them all.
///
/// It stands wherever a value does in another statement, which computes it once, of the rows of its
/// own caller: null where awaiting it answers `None`.
///
/// ```
/// use nest_rs_orm::__private::{Repo, RepoError};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     votes: i32,
/// }
///
/// # async fn read() -> Result<(), RepoError> {
/// let most = Repo::<Post>::unscoped().aggregate(Post::votes.max());
/// let first = Repo::<Post>::unscoped().filter(Post::votes.eq(most));
/// let first: Vec<Post> = first.all().await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
#[must_use = "nothing is read until it is awaited"]
pub struct RepoAggregate<V> {
    rows: RepoRows,
    /// What is asked of them all, and else whether there is one.
    asked: Option<Criteria>,
    /// What it is of no row, where that is known without asking.
    none: Option<V>,
    read: ReadAs<V>,
}

fn told(asked: Option<Criteria>) -> Told {
    asked.map_or(Told::Any, Told::Groups)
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
        Ok(self.rows.statement(told(self.asked))?.0)
    }

    async fn run(self) -> Result<V, RepoError> {
        let mut turn = UnitTurn::to_read().await?;
        let (statement, reaches) = self.rows.statement(told(self.asked))?;
        if let (false, Some(none)) = (reaches, self.none) {
            return Ok(none);
        }
        let lease = turn.lease().await?;
        let read = |row: &mut RowReader<'_>| self.read.read(row);
        Ok(lease.computed(statement, read).await?)
    }
}

impl<V: Send + 'static> IntoFuture for RepoAggregate<V> {
    type Output = Result<V, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

/// One value, which stands wherever one is compared, computed with or set: the statement asking it
/// computes it once.
impl<E, T, R: OneValue<T>> Compared<E, T> for RepoAggregate<R> {
    type Held = R::Held;

    fn compared(mut self) -> Expr {
        let asked = self.asked.unwrap_or_else(|| {
            self.rows.asked.one();
            Criteria::standing()
        });
        self.rows.subquery(Some(Box::new(asked))).value()
    }
}
