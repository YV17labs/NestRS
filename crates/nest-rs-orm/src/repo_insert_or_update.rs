//! [`RepoInsertOrUpdate`] — an insert, or the live row it meets updated.

use std::pin::Pin;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Changeset, ColumnName, Criteria, EngineError, Entity, EntityInfo, Granted, Lease, RowFilter,
    RowReader, Settable, Statement, UniqueKey,
};

use crate::error::RepoError;
use crate::insertion::Insertion;
use crate::repo_insert::{Meeting, RepoInsert, hides};
use crate::repo_scope::RepoScope;
use crate::repo_write::{LOST, RepoWrite, unwritten};
use crate::upsertion::Upsertion;

/// An insert, or the live row it meets updated: every column the insert is given is set but the
/// ones it met it by, or what `.set` says alone once it says something. The key, the dates, what
/// is granted, a field left `None` and what only fills a new row are left as they stand, but
/// `updated_at`.
///
/// Its caller inserts what they may create, and updates what they may update: a row they may not
/// is met as a plain insert meets it, by the unique key it breaks.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Tag {
///     id: i64,
///     #[column(unique)]
///     name: String,
///     uses: i64,
/// }
///
/// let tag = NewTag {
///     name: "rust".into(),
///     uses: 1,
/// };
/// let counted = Repo::<Tag>::insert(tag)
///     .or_update(Tag::name)
///     .set(Tag::uses, Tag::uses + Tag::uses.given());
/// ```
#[must_use = "nothing is written until it is awaited"]
pub struct RepoInsertOrUpdate<E, W = Granted> {
    insert: RepoInsert<E, W>,
    key: Vec<ColumnName>,
    /// What `.set` says, once it said something.
    changes: Option<Changeset>,
}

impl<E: Entity, W> RepoInsertOrUpdate<E, W> {
    pub(crate) fn new(insert: RepoInsert<E, W>, key: impl UniqueKey<E>) -> Self {
        Self {
            insert,
            key: key.columns(),
            changes: None,
        }
    }

    /// `what` becomes `value` in the row it meets, as [`RepoUpdate::set`] says.
    ///
    /// [`RepoUpdate::set`]: crate::repo_update::RepoUpdate::set
    pub fn set<V, S>(self, what: impl Settable<E, E, V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, E, V, S>, value: Option<V>) -> Self {
        let changes = self.changes.get_or_insert_default();
        changes.set_if_some(what, value);
        self
    }

    /// What the row it meets becomes.
    fn changes(&self) -> Changeset {
        if let Some(said) = &self.changes {
            return said.clone();
        }
        let (kept, mut given) = (kept(E::info()), Changeset::default());
        for column in self.insert.given.chosen(E::info()) {
            if !self.key.contains(&column) && !kept.contains(&column) {
                given.bring(column);
            }
        }
        given
    }

    /// Whom it updates a row for.
    fn updating(&self) -> RepoScope {
        self.insert.scope.by(Action::Update)
    }

    /// Of the rows `held` asks for, those it updates.
    fn reached(&self, held: &Criteria, changes: &Changeset) -> Result<RowFilter, RepoError> {
        let reached = self.updating().changing(E::info(), changes, held)?;
        Ok(reached.unwrap_or_else(RepoScope::nothing))
    }

    /// The statement that inserts it, or updates the row it meets, for a test to read: the only
    /// one it sends, where something is said of that row.
    #[doc(hidden)]
    pub fn statement(&self) -> Result<Statement, RepoError> {
        let (entity, mut changes) = (E::info(), self.changes());
        if changes.is_empty() {
            let Meeting { allowed, row, .. } = self.insert.meeting(&self.key, Action::Update)?;
            return Ok(Statement::insert_unless_met(
                entity, allowed, row, &self.key,
            ));
        }
        let (allowed, row) = self.insert.row()?;
        let met = self.reached(&Criteria::holding(&row, &self.key), &changes)?;
        changes.stamp(entity, entity.updated_at);
        let upsert = Statement::insert_or_update(entity, allowed, row, &self.key, met, changes);
        Ok(upsert)
    }

    async fn run(self) -> Result<Upsertion<E>, RepoError> {
        if self.changes().is_empty() {
            let read = self.insert.run_or_read(&self.key, Action::Update);
            return Ok(match read.await? {
                Insertion::New(row) => Upsertion::New(row),
                Insertion::Existing(row) => Upsertion::Updated(row),
            });
        }
        let (write, entity) = (RepoWrite::begin().await?, E::info());
        let mut upsert = self.statement()?;
        let read = |row: &mut RowReader<'_>| -> Result<_, EngineError> {
            Ok((E::read(row)?, row.read::<bool>()?, row.is_kept()?))
        };
        let work = async |lease: &mut Lease| {
            let asked = upsert.take_references();
            match lease.one(upsert, entity, read).await? {
                Some((row, true, kept)) => self.insert.kept((row, kept)).map(Upsertion::New),
                Some((row, false, true)) => Ok(Upsertion::Updated(row)),
                Some((_, false, false)) => {
                    Err(self.updating().outside(entity, &self.changes().columns()))
                }
                None => {
                    let keyed = !asked.is_empty();
                    unwritten(lease, self.insert.scope, entity, asked, None).await?;
                    if keyed {
                        let held = Criteria::holding(&self.insert.row()?.1, &self.key);
                        let met = self.reached(&held, &self.changes())?;
                        if !hides(entity, met, held, lease).await? {
                            return Err(lease.lost(LOST).into());
                        }
                    }
                    // The plain insert says which key it broke.
                    let plain = self.insert.statement()?;
                    self.insert.sent(lease, plain).await.map(Upsertion::New)
                }
            }
        };
        write.run(work).await
    }
}

/// The columns of `entity` the row met keeps, whatever the insert gives them: its key, its dates,
/// and what is granted, or an upsert would hand it to another tenant.
fn kept(entity: &EntityInfo) -> Vec<ColumnName> {
    let dates = [entity.created_at, entity.updated_at, entity.deleted_at];
    let columns = entity.columns.iter().enumerate();
    let kept = columns.filter(|(place, column)| {
        column.granted || entity.key.contains(place) || dates.contains(&Some(*place))
    });
    kept.map(|(_, column)| column.name).collect()
}

impl<E: Entity, W: 'static> IntoFuture for RepoInsertOrUpdate<E, W> {
    type Output = Result<Upsertion<E>, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
