//! [`Changeset`] — what a write sets.

use crate::column::Column;
use crate::column_name::ColumnName;
use crate::entity::EntityInfo;
use crate::expression::Expr;
use crate::field::Field;
use crate::minted::Minted;
use crate::settable::{Kept, Settable};
use crate::timestamp::Timestamp;
use crate::value::{ColumnType, Scalar, Value};

/// The columns one write sets, and what each becomes: a value, or what the database computes
/// from the row. Every write is written from one, so what holds a caller to the columns it may
/// write reads them here.
#[derive(Clone, Default)]
pub struct Changeset {
    changes: Vec<Change>,
}

#[derive(Clone)]
pub(crate) struct Change {
    column: ColumnName,
    pub(crate) to: Expr,
}

impl Changeset {
    /// `column` becomes `to`, whatever was said of it before.
    pub(crate) fn put(&mut self, column: ColumnName, to: Expr) {
        self.changes.retain(|change| change.column != column);
        self.changes.push(Change { column, to });
    }

    /// Every column `others` sets becomes what it says.
    pub(crate) fn put_all(&mut self, others: Self) {
        for Change { column, to } in others.changes {
            self.put(column, to);
        }
    }

    /// The columns of `entity` at `places` become this instant.
    pub(crate) fn stamp(&mut self, entity: &EntityInfo, places: impl IntoIterator<Item = usize>) {
        let now = Timestamp::now();
        for place in places {
            self.put(
                entity.columns[place].name,
                Expr::Value(Value::Timestamp(now)),
            );
        }
    }

    /// `what` becomes `value`, where there is one.
    pub(crate) fn set_if_some<E, R, V, S>(
        &mut self,
        what: impl Settable<E, R, V, S>,
        value: Option<V>,
    ) {
        if let Some(value) = value {
            what.set(value, self);
        }
    }

    /// `what` becomes `value`, as an insert sets it.
    pub fn set<E, V, S>(&mut self, what: impl Settable<E, (), V, S>, value: V) {
        what.set(value, self);
    }

    /// The member `member` of the group `group` becomes `value`.
    pub fn member<T: ColumnType>(&mut self, group: &'static str, member: &'static str, value: T) {
        let column = ColumnName {
            column: group,
            member: Some(member),
        };
        self.put(column, Expr::Value(value.into_value()));
    }

    /// The group `member` is one of becomes `value`.
    pub fn group<E, T>(&mut self, member: Column<E, T>, value: impl Field) {
        value.write(member.name.column, self);
    }

    /// `key` becomes one nobody has, where the database does not give it.
    pub fn mint<E, T: Minted>(&mut self, key: Column<E, Kept<T>>) {
        if let Some(minted) = T::minted() {
            self.put(key.name, Expr::Value(Scalar::into_value(minted)));
        }
    }

    /// All it says of `column`, taken out in the order it was said.
    pub(crate) fn take(&mut self, column: ColumnName) -> impl Iterator<Item = Change> {
        let said = move |change: &mut Change| change.column == column;
        self.changes.extract_if(.., said)
    }
}
