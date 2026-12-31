//! [`RepoUpdate`] — one row to change, found by its key.

use std::marker::PhantomData;
use std::pin::Pin;

use nest_rs_database::__private::{
    Changeset, Criteria, Entity, Lease, Settable, Statement, Timestamp, keyed,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;
use crate::repo_write::{RepoWrite, judged, unfound, unwritten};

/// The live row of `E` a key finds, and what it becomes. Awaited, once something is said of it (`S`
/// is then [`Set`]), it answers the row as it then stands.
///
/// Its caller changes a row they may update, into one they may update still: one a rule says
/// `.from` of alone may leave it. A row gone and one that is not theirs are one answer,
/// [`RepoError::NotFound`].
///
/// Each key it gives points to a row its caller may read, or it is an
/// [`UnknownReference`](RepoError::UnknownReference): but the one the row holds already.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
///     views: i64,
/// }
///
/// let seen = Repo::<Post>::unscoped().update(7).set(Post::views, Post::views + 1);
/// assert_eq!(
///     seen.statement()?.expect("a row to find").text(),
///     concat!(
///         r#"UPDATE "post" AS t1 SET "views" = (t1."views" OPERATOR(pg_catalog.+) ($1::pg_catalog.int8)) "#,
///         r#"WHERE t1."id" OPERATOR(pg_catalog.=) $2::pg_catalog.int8 "#,
///         r#"RETURNING t1."id", t1."title", t1."views""#,
///     )
/// );
/// # Ok::<(), nest_rs_orm::__private::RepoError>(())
/// ```
#[must_use = "nothing is written until something is set, and it is awaited"]
pub struct RepoUpdate<E, S = Unset> {
    scope: RepoScope,
    asked: Criteria,
    changes: Changeset,
    of: PhantomData<fn() -> (E, S)>,
}

/// Nothing is said yet of what a row becomes.
pub struct Unset;

/// What a row becomes is said.
pub struct Set;

impl<E: Entity> RepoUpdate<E> {
    pub(crate) fn new(scope: RepoScope, id: E::Key) -> Self {
        let mut asked = Criteria::default();
        asked.filter(keyed::<E>(id));
        Self::of(scope, asked, Changeset::default())
    }
}

impl<E: Entity, S> RepoUpdate<E, S> {
    pub(crate) fn of(scope: RepoScope, asked: Criteria, changes: Changeset) -> Self {
        Self {
            scope,
            asked,
            changes,
            of: PhantomData,
        }
    }

    /// `what`, a column, a group whole or a place in a document, becomes `value`, whatever was
    /// said of it before.
    pub fn set<V, M>(self, what: impl Settable<E, E, V, M>, value: V) -> RepoUpdate<E, Set> {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, M>(
        mut self,
        what: impl Settable<E, E, V, M>,
        value: Option<V>,
    ) -> RepoUpdate<E, Set> {
        self.changes.set_if_some(what, value);
        RepoUpdate::of(self.scope, self.asked, self.changes)
    }
}

impl<E: Entity> RepoUpdate<E, Set> {
    /// The statement it sends from the unit running here, for a test to read: the one that updates
    /// the row, or reads it where nothing is set, `updated_at` being left as it stands too. None
    /// where no grant of its caller's opens the entity.
    #[doc(hidden)]
    pub fn statement(&self) -> Result<Option<Statement>, RepoError> {
        let (entity, mut changes) = (E::info(), self.changes.clone());
        let reached = self.scope.changing(entity, &changes, &self.asked)?;
        Ok(reached.map(|reached| {
            if changes.is_empty() {
                return Statement::rows(entity, reached, self.asked.clone());
            }
            changes.stamp(entity, entity.updated_at, Timestamp::now());
            Statement::update(entity, reached, self.asked.clone(), changes)
        }))
    }

    async fn run(self) -> Result<E, RepoError> {
        let write = RepoWrite::begin().await?;
        let entity = E::info();
        let Some(mut update) = self.statement()? else {
            self.scope.barred(entity);
            return write.ended(Err(RepoError::NotFound));
        };
        let work = async |lease: &mut Lease| {
            let asked = update.take_references();
            match lease.one(update, entity, judged::<E>).await? {
                Some((row, true)) => Ok(row),
                Some((_, false)) => Err(self.scope.outside(entity, &self.changes.columns())),
                None => {
                    let sought = self.scope.changing(entity, &self.changes, &self.asked)?;
                    let sought = sought.map(|reached| (reached, self.asked.clone()));
                    unwritten(lease, self.scope, entity, asked, sought).await?;
                    Err(unfound(lease, self.scope, entity, self.asked).await)
                }
            }
        };
        write.run(work).await
    }
}

impl<E: Entity> IntoFuture for RepoUpdate<E, Set> {
    type Output = Result<E, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
