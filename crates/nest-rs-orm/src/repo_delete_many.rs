//! [`RepoDeleteMany`] — the rows a condition finds, deleted or given back at once.

use std::marker::PhantomData;
use std::pin::Pin;

use nest_rs_database::__private::{
    Condition, Criteria, EngineError, Entity, Lease, LinksOf, NullsSaid, OrderBy, RowCount,
    Statement, Timestamp,
};

use crate::error::RepoError;
use crate::repo_deletion::RepoDeletion;
use crate::repo_scope::RepoScope;
use crate::repo_write::RepoWrite;

/// The rows of `E` that meet a condition, erased, deleted or given back as the method making it
/// says. Awaited, it answers how many they were, less those of other rows that went with them.
///
/// ```
/// use nest_rs_database::__private::Timestamp;
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Notice {
///     id: i64,
///     created_at: Timestamp,
/// }
///
/// let old = Notice::created_at.lt(Timestamp::now());
/// let purge = Repo::<Notice>::unscoped().delete_many(old).limit(1_000);
/// assert_eq!(
///     purge.statement().unwrap().text(),
///     concat!(
///         r#"WITH nestrs_met (nestrs_k0) AS MATERIALIZED (SELECT t1."id" FROM "notice" AS t1 "#,
///         r#"WHERE t1."created_at" OPERATOR(pg_catalog.<) $1::pg_catalog.timestamptz LIMIT $2::pg_catalog.int8 "#,
///         r#"FOR UPDATE) DELETE FROM "notice" AS t1 USING nestrs_met "#,
///         r#"WHERE t1."id" OPERATOR(pg_catalog.=) nestrs_met.nestrs_k0"#,
///     )
/// );
/// ```
#[must_use = "nothing is written until it is awaited"]
pub struct RepoDeleteMany<E> {
    scope: RepoScope,
    deletion: RepoDeletion,
    asked: Criteria,
    /// Asked whatever it finds, and of a caller who reaches none.
    writable: Result<(), EngineError>,
    of: PhantomData<fn() -> E>,
}

impl<E: Entity> RepoDeleteMany<E> {
    pub(crate) fn new(scope: RepoScope, deletion: RepoDeletion, condition: Condition<E>) -> Self {
        let mut asked = Criteria::default();
        asked.filter(condition);
        Self {
            scope,
            deletion,
            asked,
            writable: Ok(()),
            of: PhantomData,
        }
    }

    /// Those of `links` that `asked` asks for.
    pub(crate) fn of(
        scope: RepoScope,
        deletion: RepoDeletion,
        links: &LinksOf,
        asked: Criteria,
    ) -> Self {
        Self {
            scope,
            deletion,
            asked,
            writable: links.writable(),
            of: PhantomData,
        }
    }

    /// The first of them in `order`, where a `limit` counts them off.
    pub fn order_by<N: NullsSaid>(mut self, order: OrderBy<E, N>) -> Self {
        self.asked.order_by(order);
        self
    }

    /// At most `limit` of them; `None` for all of them.
    pub fn limit(mut self, limit: impl RowCount) -> Self {
        self.asked.limit(limit.rows());
        self
    }

    /// The first statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(&self) -> Result<Statement, RepoError> {
        self.writable.clone()?;
        let (entity, asked) = (E::info(), self.asked.clone());
        let reached = self.scope.filter(entity, [&asked])?;
        let at = Timestamp::now();
        Ok(self.deletion.statement(entity, reached, asked, at))
    }

    async fn run(self) -> Result<u64, RepoError> {
        let (write, entity) = (RepoWrite::begin().await?, E::info());
        self.writable?;
        let reached = self.scope.filter(entity, [&self.asked])?;
        if reached.is_never() {
            return write.ended(Ok(0));
        }
        let work =
            async |lease: &mut Lease| self.deletion.run(lease, entity, reached, self.asked).await;
        write.run(work).await
    }
}

impl<E: Entity> IntoFuture for RepoDeleteMany<E> {
    type Output = Result<u64, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
