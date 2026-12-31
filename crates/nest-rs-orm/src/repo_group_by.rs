//! [`RepoGroupBy`] — the rows of a select, answered group by group.

use std::marker::PhantomData;

use nest_rs_database::__private::{
    Aggregated, Condition, Criteria, Entity, Expr, Groupable, Grouped, Listed, NullsSaid, OneValue,
    OrderBy, ReadAs, RowCount, Rows, Statement, Subquery, UnionRow, Values,
};

use crate::error::RepoError;
use crate::repo_rows::{RepoRows, Told};
use crate::repo_union::{RepoUnion, UnionSide};

/// A row for each group of those a select asks for, the ones holding the same keys: what stands
/// before `group_by` says which rows, their bounds among them, and what stands after, which groups.
///
/// Two rows are of one group where the database finds their keys equal, a null being one. A group
/// holds a row at least, and so what it adds up to is never null but where its column may be, as
/// [`Rows`] says.
///
/// ```
/// use nest_rs_database::__private::Decimal;
/// use nest_rs_orm::__private::{Repo, RepoError};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Order {
///     id: i64,
///     city: String,
///     total: Decimal,
/// }
///
/// # async fn read() -> Result<(), RepoError> {
/// let by_city: Vec<(String, i64, Decimal)> = Repo::<Order>::unscoped()
///     .filter(Order::total.gt(Decimal::from(10)))
///     .group_by(Order::city)
///     .with(Order::id.count())
///     .with(Order::total.sum())
///     .having(Order::total.sum().gt(Decimal::from(1_000)))
///     .order_by(Order::total.sum().desc())
///     .limit(20)
///     .all()
///     .await?;
/// # Ok(())
/// # }
/// ```
#[must_use = "nothing is read until it runs"]
pub struct RepoGroupBy<E, R> {
    rows: RepoRows,
    groups: Box<Criteria>,
    read: ReadAs<R>,
    of: PhantomData<fn() -> E>,
}

impl<E, R> Clone for RepoGroupBy<E, R> {
    fn clone(&self) -> Self {
        Self {
            rows: self.rows.clone(),
            groups: self.groups.clone(),
            read: self.read.clone(),
            of: PhantomData,
        }
    }
}

impl<E: Entity, R: Send + 'static> RepoGroupBy<E, R> {
    pub(crate) fn new<K: Groupable<E, Value = R>>(rows: RepoRows, keys: K) -> Self {
        let mut groups = Box::new(Criteria::new());
        let read = groups.group_by::<E, K>(keys);
        Self {
            rows,
            groups,
            read,
            of: PhantomData,
        }
    }

    /// Each group, and beside it what `aggregate` computes of its rows.
    pub fn with<A: Aggregated<E, R>>(mut self, aggregate: A) -> RepoGroupBy<E, A::Row> {
        let read = aggregate.aggregated(self.read, &mut self.groups);
        RepoGroupBy {
            rows: self.rows,
            groups: self.groups,
            read,
            of: PhantomData,
        }
    }

    /// The groups whose rows, all together, meet `condition` too.
    pub fn having(mut self, condition: Condition<Rows<E>>) -> Self {
        self.groups.filter(condition);
        self
    }

    /// The groups in `order`, by a key of theirs or by what they add up to, those it leaves equal in
    /// the orders after it, then by their keys, so that two reads answer one order. An `expression!`
    /// is typed first, since it may be of a row or of [`Rows`].
    pub fn order_by<G: Grouped<E>, N: NullsSaid>(mut self, order: OrderBy<G, N>) -> Self {
        self.groups.order_groups(order);
        self
    }

    /// At most `limit` groups; `None` for all of them.
    pub fn limit(mut self, limit: impl RowCount) -> Self {
        self.groups.limit(limit.rows());
        self
    }

    /// Past the first `offset` groups; `None` for none skipped.
    pub fn offset(mut self, offset: impl RowCount) -> Self {
        self.groups.offset(offset.rows());
        self
    }

    /// The groups it answers and what `other` does, two alike among them all being one.
    pub fn union(self, other: impl UnionSide<R>) -> RepoUnion<E, R>
    where
        R: UnionRow,
    {
        RepoUnion::of(self.rows.subquery(Some(self.groups)), self.read).union(other)
    }

    /// The groups it answers and what `other` does, each of them.
    pub fn union_all(self, other: impl UnionSide<R>) -> RepoUnion<E, R>
    where
        R: UnionRow,
    {
        RepoUnion::of(self.rows.subquery(Some(self.groups)), self.read).union_all(other)
    }

    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Statement, RepoError> {
        Ok(self.rows.statement(Told::Groups(*self.groups))?.0)
    }

    /// Every group.
    pub async fn all(self) -> Result<Vec<R>, RepoError> {
        Box::pin(self.run()).await
    }

    /// The first group.
    pub async fn one(mut self) -> Result<Option<R>, RepoError> {
        self.groups.one();
        Ok(Box::pin(self.run()).await?.pop())
    }

    async fn run(self) -> Result<Vec<R>, RepoError> {
        let read = self.read;
        let groups = Told::Groups(*self.groups);
        self.rows.all(groups, |row| read.read(row)).await
    }
}

impl<F: Entity, R> UnionSide<R> for RepoGroupBy<F, R> {
    fn side(self) -> Subquery {
        self.rows.subquery(Some(self.groups))
    }
}

/// What a condition looks in: the key of each group.
#[diagnostic::do_not_recommend]
impl<F: Entity, T: Listed, R: OneValue<T>> Values<T> for RepoGroupBy<F, R> {
    fn hold<E>(self, held: Expr, nullable: bool) -> Condition<E> {
        self.rows.subquery(Some(self.groups)).holds(held, nullable)
    }
}
