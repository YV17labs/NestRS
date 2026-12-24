//! [`InsertOrUpdate`] — an insert, or the live row it meets updated.

use crate::changeset::Changeset;
use crate::column::Column;
use crate::column_name::ColumnName;
use crate::engine_error::EngineError;
use crate::entity::{Entity, EntityInfo};
use crate::expression::{Expr, Expression};
use crate::insert::Insert;
use crate::insertion::Insertion;
use crate::lease::Lease;
use crate::order::Nulls;
use crate::settable::Settable;
use crate::statement::Statement;
use crate::unique_key::UniqueKey;
use crate::upsertion::Upsertion;
use crate::value::ColumnType;

/// An insert, or the live row it meets updated: every column the insert is given is set but the
/// ones it met it by, or what `.set` says alone once it says something. The key, the dates, what
/// is granted and what only fills a new row are left as they stand, but `updated_at`.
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

    /// The statement that inserts it, sent first.
    pub fn statement(self) -> Statement {
        self.insert.unless(&self.key)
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

    /// Insert it, or update the row it meets.
    pub async fn run(self, lease: &mut Lease) -> Result<Upsertion<E>, EngineError> {
        let Self { insert, key, .. } = self;
        let changes = self.changes.unwrap_or_else(|| {
            let given = insert.changes.clone();
            given.without(&key).without(&kept(E::info()))
        });
        Ok(match insert.run_or(&key, changes, lease).await? {
            Insertion::New(row) => Upsertion::New(row),
            Insertion::Existing(row) => Upsertion::Updated(row),
        })
    }
}

/// The columns of `entity` the row met keeps, whatever the insert gives them: its key, its dates,
/// and what is granted, or an upsert would hand it to another tenant.
fn kept(entity: &EntityInfo) -> Vec<ColumnName> {
    let dates = [entity.created_at, entity.updated_at, entity.deleted_at];
    let kept = |place: &usize| {
        entity.columns[*place].granted
            || entity.key.contains(place)
            || dates.contains(&Some(*place))
    };
    let places = (0..entity.columns.len()).filter(kept);
    places.map(|place| entity.columns[place].name).collect()
}

impl<E, T: ColumnType> Column<E, T> {
    /// What the insert gives it, in an update an `.or_update` sets.
    pub fn given(self) -> Expression<E, <T::Nulls as Nulls>::Of<T>> {
        Expression::new(Expr::Given(self.name))
    }
}
