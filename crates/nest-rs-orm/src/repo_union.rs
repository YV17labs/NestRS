//! [`RepoUnion`] — what several selects answer, as one.

use std::marker::PhantomData;

use nest_rs_database::__private::{
    Criteria, Grouped, NullsSaid, OrderBy, ReadAs, RowCount, Statement, Subquery, UnionRow,
    UnitTurn,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;

/// The rows two selects or more answer, one after the other: each side reads its own rows, held to
/// its own caller, within its own bounds, and what is said after them is of them all. Three are read
/// from left to right, and the key of a whole row, or each value left, closes an order.
///
/// ```
/// use nest_rs_orm::__private::{Repo, RepoError};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
/// }
///
/// #[entity]
/// struct Video {
///     id: i64,
///     name: String,
/// }
///
/// # async fn read() -> Result<(), RepoError> {
/// let posts = Repo::<Post>::unscoped().select((Post::id, Post::title));
/// let videos = Repo::<Video>::unscoped().select((Video::id, Video::name));
/// let both = posts.union_all(videos).order_by(Post::title.asc()).limit(20);
/// let both: Vec<(i64, String)> = both.all().await?;
/// # Ok(())
/// # }
/// ```
#[must_use = "nothing is read until it runs"]
pub struct RepoUnion<E, R> {
    /// Each side, and whether a row of it alike one before it is left out.
    sides: Vec<(bool, Subquery)>,
    asked: Criteria,
    read: ReadAs<R>,
    of: PhantomData<fn() -> E>,
}

impl<E, R> Clone for RepoUnion<E, R> {
    fn clone(&self) -> Self {
        Self {
            sides: self.sides.clone(),
            asked: self.asked.clone(),
            read: self.read.clone(),
            of: PhantomData,
        }
    }
}

/// What a side of a union of `R`s is: a select that answers them, or groups that do.
#[diagnostic::on_unimplemented(
    message = "a side of this union answers `{R}`, and this is a `{Self}`",
    label = "answers something else",
    note = "each side answers the same values: `.select((Post::id, Post::title))` and `.select((Video::id, Video::name))`"
)]
pub trait UnionSide<R> {
    /// It as the statement of the union writes it.
    #[doc(hidden)]
    fn side(self) -> Subquery;
}

impl<E, R: UnionRow> RepoUnion<E, R> {
    /// One of the rows `first` answers, each read as `read` says.
    pub(crate) fn of(first: Subquery, read: ReadAs<R>) -> Self {
        Self {
            sides: vec![(false, first)],
            asked: Criteria::new(),
            read,
            of: PhantomData,
        }
    }

    /// And the rows `other` answers, two alike among them all being one.
    pub fn union(mut self, other: impl UnionSide<R>) -> Self {
        self.sides.push((true, other.side()));
        self
    }

    /// And the rows `other` answers, each of them.
    pub fn union_all(mut self, other: impl UnionSide<R>) -> Self {
        self.sides.push((false, other.side()));
        self
    }

    /// The rows in `order`, by a value the first side answers, those it leaves equal in the orders after
    /// it, then by each other value. An `expression!` is typed first, as for the groups of a
    /// [`RepoGroupBy`](crate::repo_group_by::RepoGroupBy).
    ///
    /// Texts sort as the database does. A filter that takes up a page by the last one compares as its
    /// column does: where that has a collation of its own, write
    /// `expression!("{Song::title} COLLATE \"default\"" as String).gt(last)`.
    pub fn order_by<G: Grouped<E>, N: NullsSaid>(mut self, order: OrderBy<G, N>) -> Self {
        self.asked.order_union(&self.sides[0].1, order);
        self
    }

    /// At most `limit` rows of them all; `None` for all of them.
    pub fn limit(mut self, limit: impl RowCount) -> Self {
        self.asked.limit(limit.rows());
        self
    }

    /// Past the first `offset` rows of them all; `None` for none skipped.
    pub fn offset(mut self, offset: impl RowCount) -> Self {
        self.asked.offset(offset.rows());
        self
    }

    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Statement, RepoError> {
        self.stated(false)
    }

    fn stated(self, counted: bool) -> Result<Statement, RepoError> {
        RepoScope::uniting(&self.sides, &self.asked)?;
        Ok(Statement::union(self.sides, self.asked, counted))
    }

    /// Every row.
    pub async fn all(self) -> Result<Vec<R>, RepoError> {
        Box::pin(self.run()).await
    }

    /// How many rows [`all`](Self::all) would answer, its bounds counted in.
    pub async fn count(mut self) -> Result<u64, RepoError> {
        self.asked.bare();
        Box::pin(self.run_count()).await
    }

    async fn run(self) -> Result<Vec<R>, RepoError> {
        let mut turn = UnitTurn::to_read().await?;
        let read = self.read.clone();
        let statement = self.stated(false)?;
        let lease = turn.lease().await?;
        Ok(lease.answered(statement, |row| read.read(row)).await?)
    }

    async fn run_count(self) -> Result<u64, RepoError> {
        let mut turn = UnitTurn::to_read().await?;
        let statement = self.stated(true)?;
        let lease = turn.lease().await?;
        let count = lease.computed(statement, |row| row.read::<i64>());
        Ok(count.await?.unsigned_abs())
    }
}
