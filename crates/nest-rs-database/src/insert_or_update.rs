//! [`InsertOrUpdate`] — an insert, or the live row it meets updated.

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::engine_error::EngineError;
use crate::entity::{Entity, EntityInfo};
use crate::expression::Expr;
use crate::insert::Insert;
use crate::insertion::Insertion;
use crate::lease::Lease;
use crate::row_reader::RowReader;
use crate::settable::Settable;
use crate::statement::Statement;
use crate::table;
use crate::unique_key::UniqueKey;
use crate::upsertion::Upsertion;

/// An insert, or the live row it meets updated: every column the insert is given is set but the
/// ones it met it by, or what `.set` says alone once it says something. The key, the dates, what
/// is granted and what only fills a new row are left as they stand, but `updated_at`.
///
/// ```
/// use nest_rs_database::__private::Insert;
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
/// let counted = Insert::unscoped(tag)
///     .or_update(Tag::name)
///     .set(Tag::uses, Tag::uses + Tag::uses.given());
/// ```
#[must_use = "nothing is written until it runs"]
pub struct InsertOrUpdate<E> {
    insert: Insert<E>,
    key: Vec<ColumnName>,
    /// What `.set` says, once it said something.
    changes: Option<Changeset>,
}

impl<E: Entity> InsertOrUpdate<E> {
    pub(crate) fn new(insert: Insert<E>, key: impl UniqueKey<E>) -> Self {
        Self {
            insert,
            key: key.columns(),
            changes: None,
        }
    }

    /// `what` becomes `value` in the row it meets, as [`Update::set`] says.
    ///
    /// [`Update::set`]: crate::update::Update::set
    pub fn set<V, S>(self, what: impl Settable<E, E, V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, E, V, S>, value: Option<V>) -> Self {
        let changes = self.changes.get_or_insert_default();
        changes.set_if_some(what, value);
        self
    }

    /// The statement that inserts it, or updates the live row it meets: the only one it sends,
    /// where something is said of that row.
    pub fn statement(self) -> Statement {
        let (entity, mut changes) = (E::info(), self.changes());
        if changes.is_empty() {
            return table::insert_unless_met(entity, self.insert.row(), &self.key);
        }
        changes.stamp(entity, entity.updated_at);
        table::insert_or_update(entity, self.insert.row(), &self.key, changes)
    }

    /// What the row it meets becomes.
    fn changes(&self) -> Changeset {
        if let Some(said) = &self.changes {
            return said.clone();
        }
        let (kept, mut given) = (kept(E::info()), Changeset::default());
        for column in self.insert.changes.columns() {
            if !self.key.contains(&column) && !kept.contains(&column) {
                given.put(column, Expr::Given(column));
            }
        }
        given
    }

    /// Insert it, or update the row it meets, which is read where nothing is said of it.
    pub async fn run(self, lease: &mut Lease) -> Result<Upsertion<E>, EngineError> {
        if self.changes().is_empty() {
            return Ok(match self.insert.run_or_read(&self.key, lease).await? {
                Insertion::New(row) => Upsertion::New(row),
                Insertion::Existing(row) => Upsertion::Updated(row),
            });
        }
        let read = |row: &mut RowReader<'_>| {
            let read = E::read(row)?;
            let inserted = row.beside::<bool>()?;
            Ok((if inserted {
                Upsertion::New
            } else {
                Upsertion::Updated
            })(read))
        };
        let (entity, plain) = (E::info(), table::insert(E::info(), self.insert.row()));
        let upsert = self.statement();
        let work = async |lease: &mut Lease| match lease.one(upsert, entity, read).await? {
            Some(done) => Ok(done),
            // The row it met is a deleted one: the plain insert says which key it broke.
            None => lease
                .inserted(plain, entity, E::read)
                .await
                .map(Upsertion::New),
        };
        lease.in_transaction(work).await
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
