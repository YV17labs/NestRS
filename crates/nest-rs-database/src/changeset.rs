//! [`Changeset`] — what a write sets.

use std::collections::BTreeSet;

use crate::column::Column;
use crate::column_name::ColumnName;
use crate::entity::EntityInfo;
use crate::expression::Expr;
use crate::field::Field;
use crate::minted::Minted;
use crate::settable::{Kept, Settable};
use crate::timestamp::Timestamp;
use crate::value::{ColumnType, Scalar, SqlType, Value};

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
    /// The keys leading to the place set in a document; none for the column whole.
    pub(crate) keys: Vec<&'static str>,
    pub(crate) to: Expr,
}

const TWICE: &str = "it is set whole, then at one of its places: write one of the two";

const NOT_GIVEN: &str = "`.given()` is what the insert of an `.or_update` gives a column, and none \
                         gives this one: give it with `.set` on the insert";

impl Changeset {
    /// `column` becomes `to`, whatever was said of it before.
    pub(crate) fn put(&mut self, column: ColumnName, to: Expr) {
        self.changes.retain(|change| change.column != column);
        self.changes.push(Change {
            column,
            keys: Vec::new(),
            to,
        });
    }

    /// What stands at `keys` in the document of `column` becomes `to`, the rest of it kept.
    pub(crate) fn put_at(&mut self, column: ColumnName, keys: Vec<&'static str>, to: Value) {
        let whole = |change: &Change| change.column == column && change.keys.is_empty();
        let to = if self.changes.iter().any(whole) {
            Value::Refused(SqlType::Json, TWICE)
        } else {
            to
        };
        let to = Expr::Value(to);
        self.changes.push(Change { column, keys, to });
    }

    /// Every column `others` sets becomes what it says.
    pub(crate) fn put_all(&mut self, others: Self) {
        for Change { column, to, .. } in others.changes {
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

    pub(crate) fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// What it gives `column`, or a value never sent where it gives none.
    pub(crate) fn given(&self, column: ColumnName) -> Expr {
        let mut changes = self.changes.iter();
        let given = changes.find(|change| change.column == column);
        given.map_or(
            Expr::Value(Value::Refused(SqlType::Text, NOT_GIVEN)),
            |change| change.to.clone(),
        )
    }

    /// All it says of `column`, taken out in the order it was said.
    pub(crate) fn take(&mut self, column: ColumnName) -> impl Iterator<Item = Change> {
        let said = move |change: &mut Change| change.column == column;
        self.changes.extract_if(.., said)
    }

    /// The objects leading to the places of `column` it sets, each made where a null or nothing
    /// stands, the outermost first: a subscript makes none under a null, and an array to hold a
    /// key that reads as a number.
    pub(crate) fn parents(&self, column: ColumnName) -> impl Iterator<Item = Change> + use<> {
        let paths = self.changes.iter().filter(|change| change.column == column);
        let parents: BTreeSet<Vec<&'static str>> = paths
            .flat_map(|path| (1..path.keys.len()).map(|end| path.keys[..end].to_vec()))
            .collect();
        parents.into_iter().map(move |keys| {
            let path = keys.iter().map(|key| Value::Text((*key).to_owned()));
            let path = Value::List(&SqlType::Text, path.collect());
            let to = Expr::Written(
                &["coalesce(nullif(", " #> ", ", 'null'), '{}')"],
                vec![Expr::Column(column), Expr::Value(path)],
            );
            Change { column, keys, to }
        })
    }

    /// What it says of every column but `columns`.
    pub(crate) fn without(mut self, columns: &[ColumnName]) -> Self {
        self.changes
            .retain(|change| !columns.contains(&change.column));
        self
    }
}
