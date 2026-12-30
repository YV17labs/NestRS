//! [`RepoSelect`] — the rows of an entity a statement reads.

use std::marker::PhantomData;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Condition, Criteria, Entity, NullsSaid, OrderBy, RowFilter, SoftDeletable, Statement, UnitTurn,
    keyed,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;
use crate::row_count::RowCount;

/// The rows of `E` that [`Repo`](crate::repo::Repo) lets through, narrowed, put in an order and
/// counted off by its own methods. Whose they are is read off the unit it runs in, when it runs.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
/// }
///
/// let page = Repo::<Post>::unscoped().filter(Post::title.eq("Rust")).limit(20);
/// assert_eq!(
///     page.statement().unwrap().text(),
///     concat!(
///         r#"SELECT t1."id", t1."title" FROM "post" AS t1 "#,
///         r#"WHERE t1."title" OPERATOR(pg_catalog.=) $1::pg_catalog.text LIMIT $2::pg_catalog.int8"#,
///     )
/// );
/// ```
#[must_use = "nothing is read until it runs"]
pub struct RepoSelect<E> {
    scope: RepoScope,
    deleted: bool,
    asked: Criteria,
    of: PhantomData<fn() -> E>,
}

impl<E: Entity> RepoSelect<E> {
    pub(crate) fn new(scope: RepoScope) -> Self {
        Self {
            scope,
            // A delete erases a row a soft delete stamped too.
            deleted: matches!(scope, RepoScope::Caller(Action::Delete)),
            asked: Criteria::default(),
            of: PhantomData,
        }
    }

    /// The same rows, and the ones a soft delete stamped.
    pub(crate) fn with_deleted(self) -> Self
    where
        E: SoftDeletable,
    {
        Self {
            deleted: true,
            ..self
        }
    }

    /// The rows that meet `condition` too, whatever the filters before it.
    pub fn filter(mut self, condition: Condition<E>) -> Self {
        self.asked.filter(condition);
        self
    }

    /// The rows in `order`, those it leaves equal in the orders after it, then by the key,
    /// so that two reads answer one order.
    pub fn order_by<N: NullsSaid>(mut self, order: OrderBy<E, N>) -> Self {
        self.asked.order_by(order);
        self
    }

    /// At most `limit` rows; `None` for all of them.
    pub fn limit(mut self, limit: impl RowCount) -> Self {
        self.asked.limit(limit.rows());
        self
    }

    /// Past the first `offset` rows; `None` for none skipped.
    pub fn offset(mut self, offset: impl RowCount) -> Self {
        self.asked.offset(offset.rows());
        self
    }

    fn filtered(&self) -> Result<RowFilter, RepoError> {
        let filter = self.scope.filter(E::info())?;
        Ok(match self.deleted {
            true => filter.with_deleted(),
            false => filter,
        })
    }

    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Statement, RepoError> {
        Ok(Statement::rows(E::info(), self.filtered()?, self.asked))
    }

    /// The same, and none where no row answers it whatever the table holds.
    fn answerable(self) -> Result<Option<Statement>, RepoError> {
        let filter = self.filtered()?;
        let answerable = !filter.is_never();
        Ok(answerable.then(|| Statement::rows(E::info(), filter, self.asked)))
    }

    /// Every row it reads.
    pub async fn all(self) -> Result<Vec<E>, RepoError> {
        Box::pin(self.run()).await
    }

    /// The first row it reads.
    pub async fn one(mut self) -> Result<Option<E>, RepoError> {
        self.asked.one();
        Ok(Box::pin(self.run()).await?.pop())
    }

    /// The row whose key is `id`, where it is one of them. Where the table lets several rows hold
    /// it, that is refused, as a write of it is.
    pub async fn find_by_id(mut self, id: E::Key) -> Result<Option<E>, RepoError> {
        self.asked.filter(keyed::<E>(id));
        Box::pin(self.run_one()).await
    }

    async fn run(self) -> Result<Vec<E>, RepoError> {
        let mut turn = UnitTurn::to_read().await?;
        let Some(statement) = self.answerable()? else {
            return Ok(Vec::new());
        };
        Ok(turn.lease().await?.answered(statement, E::read).await?)
    }

    async fn run_one(self) -> Result<Option<E>, RepoError> {
        let mut turn = UnitTurn::to_read().await?;
        let Some(statement) = self.answerable()? else {
            return Ok(None);
        };
        let lease = turn.lease().await?;
        Ok(lease.one(statement, E::info(), E::read).await?)
    }
}
