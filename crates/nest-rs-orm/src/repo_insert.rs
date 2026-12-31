//! [`RepoInsert`] — one row to insert.

use std::marker::PhantomData;
use std::pin::Pin;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Changeset, ColumnName, Criteria, Entity, EntityInfo, Granted, Insertable, Lease, RowFilter,
    Settable, Statement, UniqueKey,
};

use crate::error::RepoError;
use crate::fresh_rows::FreshRows;
use crate::insertion::Insertion;
use crate::repo_insert_or_existing::RepoInsertOrExisting;
use crate::repo_insert_or_update::RepoInsertOrUpdate;
use crate::repo_scope::RepoScope;
use crate::repo_write::{LOST, RepoWrite, judged, unwritten};

/// One row of `E` to insert: what its caller gives, and beside it its key, its dates, its defaults
/// and, in the columns marked `granted` or `tenant` alone, the one value their grants hold each to.
/// What a grant asks of any other column is judged of the row and never written. Awaited, it
/// answers the row as the database keeps it.
///
/// Each key it gives points to a row its caller may read, or it is an
/// [`UnknownReference`](RepoError::UnknownReference).
///
/// `W` is `()` where `Repo::<Post>::unscoped()` makes it: its key and its dates may then be said.
///
/// ```
/// use nest_rs_database::__private::Timestamp;
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
///     #[column(default = 1)]
///     version: i32,
///     created_at: Timestamp,
/// }
///
/// let post = Repo::<Post>::unscoped().insert(NewPost { title: "Rust".into() });
/// assert_eq!(
///     post.statement().unwrap().text(),
///     concat!(
///         r#"INSERT INTO "post" AS t1 ("title", "version", "created_at") "#,
///         "VALUES ($1::pg_catalog.text, $2::pg_catalog.int4, $3::pg_catalog.timestamptz) ",
///         r#"RETURNING t1."id", t1."title", t1."version", t1."created_at""#,
///     )
/// );
/// ```
#[must_use = "nothing is written until it is awaited"]
pub struct RepoInsert<E, W = Granted> {
    pub(crate) scope: RepoScope,
    /// What its caller gives.
    pub(crate) given: Changeset,
    of: PhantomData<fn() -> (E, W)>,
}

impl<E: Entity, W> RepoInsert<E, W> {
    pub(crate) fn new(scope: RepoScope, new: impl Insertable<Entity = E>) -> Self {
        Self {
            scope,
            given: Changeset::of(new),
            of: PhantomData,
        }
    }

    /// One of `row`, filled already: given again, it makes the same.
    pub(crate) fn filled(scope: RepoScope, row: Changeset) -> Self {
        Self {
            scope,
            given: row,
            of: PhantomData,
        }
    }

    /// `what`, a column or a group whole, becomes `value`, whatever was said of it before.
    pub fn set<V, S>(self, what: impl Settable<E, W, V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, W, V, S>, value: Option<V>) -> Self {
        self.given.set_if_some(what, value);
        self
    }

    /// It, or the live row already holding what it gives `key`, left as it stands: a unique
    /// column, or a tuple of the columns one `unique(…)` names. A null there meets no row, and is
    /// refused unsent.
    pub fn or_existing(self, key: impl UniqueKey<E>) -> RepoInsertOrExisting<E, W> {
        RepoInsertOrExisting::new(self, key)
    }

    /// It, or the live row already holding what it gives `key`, updated.
    pub fn or_update(self, key: impl UniqueKey<E>) -> RepoInsertOrUpdate<E, W> {
        RepoInsertOrUpdate::new(self, key)
    }

    /// What its caller may insert, and the whole row: what fills a column by itself, then what
    /// their grants hold it to, then what they give.
    pub(crate) fn row(&self) -> Result<(RowFilter, Changeset), RepoError> {
        let mut fresh = FreshRows::of(self.scope, E::info());
        let (alike, row) = fresh.row::<E>(self.given.clone())?;
        Ok((fresh.alike.swap_remove(alike).allowed, row))
    }

    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(&self) -> Result<Statement, RepoError> {
        let (allowed, row) = self.row()?;
        Ok(Statement::insert(E::info(), allowed, row))
    }

    /// The row inserted, where its caller may leave it so.
    pub(crate) fn kept(&self, (row, kept): (E, bool)) -> Result<E, RepoError> {
        let entity = E::info();
        match kept {
            true => Ok(row),
            false => Err(self.scope.outside(entity, &self.given.chosen(entity))),
        }
    }

    /// The row `insert` writes, or why it wrote none.
    pub(crate) async fn sent(
        &self,
        lease: &mut Lease,
        mut insert: Statement,
    ) -> Result<E, RepoError> {
        let (entity, asked) = (E::info(), insert.take_references());
        if let Some(new) = lease.one(insert, entity, judged::<E>).await? {
            return self.kept(new);
        }
        let keyed = !asked.is_empty();
        unwritten(lease, self.scope, entity, asked, None).await?;
        Err(Self::kept_out(lease, keyed))
    }

    /// Why no row was written though each key it gives, where it is `keyed`, is one it may.
    pub(crate) fn kept_out(lease: &mut Lease, keyed: bool) -> RepoError {
        if keyed {
            return lease.lost(LOST).into();
        }
        let name = E::info().name;
        RepoError::other(format!(
            "a trigger of its table kept the row of `{name}` out, or an expression it gives answers \
             none: nothing it wrote is kept"
        ))
    }

    /// What it sends unless a live row holds what it gives `key`, and the rows that do, of which its
    /// caller reaches those they reach by `action`.
    pub(crate) fn meeting(&self, key: &[ColumnName], action: Action) -> Result<Meeting, RepoError> {
        let (allowed, row) = self.row()?;
        let held = Criteria::holding(&row, key);
        let reached = self.scope.by(action).filter(E::info(), [&held])?;
        Ok(Meeting {
            allowed,
            row,
            held,
            reached,
        })
    }

    async fn run(self) -> Result<E, RepoError> {
        let write = RepoWrite::begin().await?;
        let insert = self.statement()?;
        write
            .run(async |lease: &mut Lease| self.sent(lease, insert).await)
            .await
    }

    pub(crate) async fn run_or_read(
        self,
        key: &[ColumnName],
        action: Action,
    ) -> Result<Insertion<E>, RepoError> {
        let (write, met) = (RepoWrite::begin().await?, self.meeting(key, action)?);
        write
            .run(async |lease: &mut Lease| self.sent_or_read(lease, met, key).await)
            .await
    }

    /// Insert the row of `met`, unless a live one holds what it gives `key`: that one is then answered
    /// as it stands, where its caller reaches it. One met that is gone by the read leaves the key
    /// free, so all of it is asked for once more. The plain insert then says what keeps it out.
    pub(crate) async fn sent_or_read(
        &self,
        lease: &mut Lease,
        met: Meeting,
        key: &[ColumnName],
    ) -> Result<Insertion<E>, RepoError> {
        let entity = E::info();
        let Meeting {
            allowed,
            row,
            held,
            reached,
        } = met;
        for _ in 0..2 {
            let mut insert =
                Statement::insert_unless_met(entity, allowed.clone(), row.clone(), key);
            let asked = insert.take_references();
            if let Some(new) = lease.one(insert, entity, judged::<E>).await? {
                return self.kept(new).map(Insertion::New);
            }
            let met = Statement::rows(entity, reached.clone(), held.clone());
            let mut met = lease.answered(met, E::read).await?;
            // One alone holds a unique key: beside it, a snapshot shows the one erased since.
            if met.len() > 1 {
                return Err(lease.lost(LOST).into());
            }
            if let Some(met) = met.pop() {
                return Ok(Insertion::Existing(met));
            }
            unwritten(lease, self.scope, entity, asked, None).await?;
            if hides(entity, reached.clone(), held.clone(), lease).await? {
                break;
            }
        }
        let plain = Statement::insert(entity, allowed, row);
        self.sent(lease, plain).await.map(Insertion::New)
    }
}

/// An insert that a live row may keep out.
pub(crate) struct Meeting {
    /// What its caller may insert.
    pub(crate) allowed: RowFilter,
    pub(crate) row: Changeset,
    /// The rows that keep it out.
    pub(crate) held: Criteria,
    /// Those its caller reaches.
    pub(crate) reached: RowFilter,
}

/// Whether there are rows of `entity` that `asked` asks for, live or deleted, and `reached` reaches
/// none of them.
pub(crate) async fn hides(
    entity: &'static EntityInfo,
    reached: RowFilter,
    asked: Criteria,
    lease: &mut Lease,
) -> Result<bool, RepoError> {
    let hidden = Statement::hidden(entity, reached, asked);
    Ok(lease.computed(hidden, |row| row.read()).await?)
}

impl<E: Entity, W: 'static> IntoFuture for RepoInsert<E, W> {
    type Output = Result<E, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}
