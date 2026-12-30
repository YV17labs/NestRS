//! [`RepoUpdateMany`] — the rows a condition finds, changed at once.

use std::marker::PhantomData;
use std::pin::Pin;

use nest_rs_database::__private::{
    Changeset, Condition, Criteria, Entity, Lease, NullsSaid, OrderBy, RowCount, Settable,
    Statement, Timestamp,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;
use crate::repo_update::{Set, Unset};
use crate::repo_write::{RepoWrite, unwritten};

/// The live rows of `E` that meet a condition, and what each becomes. Awaited, once something is
/// said of them, it answers how many it changed.
///
/// Its caller changes those they may update, each into one they may update still: where one of them
/// would not be, none is changed.
#[must_use = "nothing is written until something is set, and it is awaited"]
pub struct RepoUpdateMany<E, S = Unset> {
    scope: RepoScope,
    asked: Criteria,
    changes: Changeset,
    of: PhantomData<fn() -> (E, S)>,
}

impl<E: Entity> RepoUpdateMany<E> {
    pub(crate) fn new(scope: RepoScope, condition: Condition<E>) -> Self {
        let mut asked = Criteria::default();
        asked.filter(condition);
        Self::of(scope, asked, Changeset::default())
    }
}

impl<E: Entity, S> RepoUpdateMany<E, S> {
    fn of(scope: RepoScope, asked: Criteria, changes: Changeset) -> Self {
        Self {
            scope,
            asked,
            changes,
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

    /// `what` becomes `value` in each, as [`RepoUpdate::set`] says.
    ///
    /// [`RepoUpdate::set`]: crate::repo_update::RepoUpdate::set
    pub fn set<V, M>(self, what: impl Settable<E, E, V, M>, value: V) -> RepoUpdateMany<E, Set> {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, M>(
        mut self,
        what: impl Settable<E, E, V, M>,
        value: Option<V>,
    ) -> RepoUpdateMany<E, Set> {
        self.changes.set_if_some(what, value);
        RepoUpdateMany::of(self.scope, self.asked, self.changes)
    }
}

impl<E: Entity> RepoUpdateMany<E, Set> {
    /// The statement it sends from the unit running here, for a test to read: none where nothing is
    /// set, or no grant of its caller's opens the entity.
    #[doc(hidden)]
    pub fn statement(&self) -> Result<Option<Statement>, RepoError> {
        let (entity, mut changes) = (E::info(), self.changes.clone());
        let reached = self.scope.changing(entity, &changes, &self.asked)?;
        Ok(reached.filter(|_| !changes.is_empty()).map(|reached| {
            changes.stamp(entity, entity.updated_at, Timestamp::now());
            Statement::update_many(entity, reached, self.asked.clone(), changes)
        }))
    }

    async fn run(self) -> Result<u64, RepoError> {
        let write = RepoWrite::begin().await?;
        let Some(mut update) = self.statement()? else {
            return write.ended(Ok(0));
        };
        let entity = E::info();
        let work = async |lease: &mut Lease| {
            let asked = update.take_references();
            match lease.wrote(update).await? {
                (0, 0) => {
                    let sought = self.scope.changing(entity, &self.changes, &self.asked)?;
                    let sought = sought.map(|reached| (reached, self.asked));
                    unwritten(lease, self.scope, entity, asked, sought).await?;
                    Ok(0)
                }
                (changed, 0) => Ok(changed),
                _ => Err(self.scope.outside(entity, &self.changes.columns())),
            }
        };
        write.run(work).await
    }
}

impl<E: Entity> IntoFuture for RepoUpdateMany<E, Set> {
    type Output = Result<u64, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
