//! [`Changeset`] — what a write sets.

use std::collections::BTreeSet;

use crate::column::Column;
use crate::column_name::ColumnName;
use crate::comparison::list;
use crate::entity::EntityInfo;
use crate::expression::Expr;
use crate::field::Field;
use crate::insertable::Insertable;
use crate::minted::Minted;
use crate::settable::{Kept, Settable};
use crate::sql::operator;
use crate::timestamp::Timestamp;
use crate::value::{ColumnType, SqlType, Value};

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
    /// Whether its caller said it, and did not leave it out of a `New…`.
    pub(crate) said: bool,
}

impl Change {
    /// Whether it leaves its column null.
    pub(crate) fn is_null(&self) -> bool {
        matches!(self.to, Expr::Value(Value::Null(_)))
    }
}

const TWICE: &str = "it is set whole, then at one of its places: write one of the two";

impl Changeset {
    /// What `new` gives a fresh row, a field all null being one an input did not carry.
    pub fn of(new: impl Insertable) -> Self {
        let mut given = Self::default();
        new.write(&mut given);
        let held = given.changes.iter().filter(|change| !change.is_null());
        // The field of a group's columns, which are one value.
        let held: Vec<_> = held.map(|change| change.column.column).collect();
        for change in &mut given.changes {
            change.said = held.contains(&change.column.column);
        }
        given
    }

    /// `column` becomes `to`, whatever was said of it before.
    pub(crate) fn put(&mut self, column: ColumnName, to: Expr) {
        self.changes.retain(|change| change.column != column);
        self.changes.push(Change {
            column,
            keys: Vec::new(),
            to,
            said: true,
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
        self.changes.push(Change {
            column,
            keys,
            to,
            said: true,
        });
    }

    /// Every column `given` sets becomes what it says, one its caller left out staying as it was.
    pub fn put_given(&mut self, given: Self) {
        for change in given.changes {
            if change.said {
                self.put(change.column, change.to);
            } else if !self.changes.iter().any(|held| held.column == change.column) {
                self.changes.push(change);
            }
        }
    }

    /// The value it sets `column` to, where its column holds it as it is: one that rounds may hold
    /// another.
    pub(crate) fn kept_as_given(&self, column: ColumnName) -> Option<&Value> {
        let whole =
            |change: &&Change| change.said && change.column == column && change.keys.is_empty();
        match &self.changes.iter().find(whole)?.to {
            Expr::Value(
                value @ (Value::Null(_)
                | Value::Uuid(_)
                | Value::Text(_)
                | Value::Label(..)
                | Value::SmallInt(_)
                | Value::Int(_)
                | Value::BigInt(_)
                | Value::Bool(_)),
            ) => Some(value),
            _ => None,
        }
    }

    /// The columns of `entity` at `places` become this instant.
    pub fn stamp(&mut self, entity: &EntityInfo, places: impl IntoIterator<Item = usize>) {
        let now = Timestamp::now();
        for place in places {
            self.put(
                entity.columns[place].name,
                Expr::Value(Value::Timestamp(now)),
            );
        }
    }

    /// `what` becomes `value`, where there is one.
    pub fn set_if_some<E, R, V, S>(&mut self, what: impl Settable<E, R, V, S>, value: Option<V>) {
        if let Some(value) = value {
            what.set(value, self);
        }
    }

    /// `column` becomes `value`, whatever was said of it before.
    pub fn fill(&mut self, column: ColumnName, value: Value) {
        self.put(column, Expr::Value(value));
    }

    /// `column` becomes what the insert it stands beside gives it.
    pub fn bring(&mut self, column: ColumnName) {
        self.put(column, Expr::Given(column));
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
            self.put(key.name, Expr::Value(minted));
        }
    }

    /// Whether it sets nothing.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// What it sets each of `columns` to, whole, those it leaves to the database left out.
    pub(crate) fn given(&self, columns: &[ColumnName]) -> impl Iterator<Item = (ColumnName, Expr)> {
        let changes = self.changes.iter().filter(|change| change.keys.is_empty());
        let named = changes.filter(|change| columns.contains(&change.column));
        named.map(|change| (change.column, change.to.clone()))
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
            let held = [Expr::Column(column), list::<String>(&keys)];
            // `nullif` takes no schema for the `=` it looks for.
            let to = Expr::Written(
                &[
                    "CASE WHEN coalesce(",
                    operator!("#>"),
                    concat!(", 'null')", operator!("="), "'null' THEN '{}' ELSE "),
                    operator!("#>"),
                    " END",
                ],
                [held.clone(), held].concat(),
            );
            Change {
                column,
                keys,
                to,
                said: true,
            }
        })
    }

    /// The columns it sets, each once.
    pub fn columns(&self) -> Vec<ColumnName> {
        let mut columns = Vec::new();
        for Change { column, .. } in &self.changes {
            if !columns.contains(column) {
                columns.push(*column);
            }
        }
        columns
    }

    /// The columns its caller said something of, each once: not those they left out of a `New…`.
    pub fn said(&self) -> Vec<ColumnName> {
        let mut columns = self.columns();
        columns.retain(|column| {
            let mut changes = self.changes.iter();
            changes.any(|change| change.said && change.column == *column)
        });
        columns
    }

    /// Of the columns an insert sets, those its caller chose: what they said, but the key, which
    /// addresses the row, save for a part of it that says whose the row is.
    pub fn chosen(&self, entity: &EntityInfo) -> Vec<ColumnName> {
        let key = entity.key.iter().map(|&place| &entity.columns[place]);
        let addresses: Vec<_> = key.filter(|key| !key.granted).map(|key| key.name).collect();
        let mut chosen = self.said();
        chosen.retain(|column| !addresses.contains(column));
        chosen
    }
}
