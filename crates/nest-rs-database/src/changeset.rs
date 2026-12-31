//! [`Changeset`] — what a write sets.

use std::collections::BTreeSet;
use std::slice;

use crate::asked_columns::AskedColumns;
use crate::column::Column;
use crate::column_name::ColumnName;
use crate::comparison::list;
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::{ColumnInfo, Entity, EntityInfo};
use crate::expression::Expr;
use crate::field::Field;
use crate::insertable::Insertable;
use crate::json::is_one_document;
use crate::key::Key;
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
    /// Whether its caller said it: neither left out of a `New…`, nor filled for them.
    said: bool,
}

impl Change {
    /// Whether it leaves its column null.
    pub(crate) fn is_null(&self) -> bool {
        matches!(self.to, Expr::Value(Value::Null(_)))
    }
}

/// Whether a column holds the two alike.
fn alike(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Json(one), Value::Json(other)) => is_one_document(one, other),
        (Value::List(_, one), Value::List(_, other)) => {
            let mut each = one.iter().zip(other);
            one.len() == other.len() && each.all(|(one, other)| alike(one, other))
        }
        _ => Key(slice::from_ref(one)) == Key(slice::from_ref(other)),
    }
}

const TWICE: &str = "it is set whole, then at one of its places: write one of the two";

impl Changeset {
    /// What `new` gives a fresh row, a null being a column an input did not carry.
    pub fn of<N: Insertable>(new: N) -> Self {
        let mut given = Self {
            changes: Vec::with_capacity(N::Entity::info().columns.len()),
        };
        new.write(&mut given);
        for change in &mut given.changes {
            change.said = !change.is_null();
        }
        given
    }

    /// What `said` says goes over what this does.
    pub fn over(&mut self, said: &Self) {
        for change in &said.changes {
            self.put(change.column, change.to.clone());
        }
    }

    /// Whether a list holds what it gives each column: a whole value, and one a column takes.
    pub fn is_plain(&self) -> bool {
        self.changes.iter().all(|change| {
            let value = match &change.to {
                Expr::Value(value) if change.keys.is_empty() => value,
                _ => return false,
            };
            value.unwritable().is_none()
        })
    }

    /// Each column it sets, and whether its caller said it.
    pub fn outline(&self) -> impl Iterator<Item = (ColumnName, bool)> {
        let changes = self.changes.iter();
        changes.map(|change| (change.column, change.said))
    }

    /// The value it sets `column` to, where it is no null.
    pub fn value(&self, column: ColumnName) -> Option<&Value> {
        let held = self.held(column)?;
        (!matches!(held, Value::Null(_))).then_some(held)
    }

    /// The value it sets `column` to, a null being one.
    pub fn held(&self, column: ColumnName) -> Option<&Value> {
        match self.whole(column)? {
            Expr::Value(value) => Some(value),
            _ => None,
        }
    }

    /// What it gives the columns of `key`, by which the row of `entity` it makes meets the live one
    /// holding the same: none where [`Statement::insert_unless_met`] says why it meets none, nor where
    /// the database computes it.
    ///
    /// [`Statement::insert_unless_met`]: crate::statement::Statement::insert_unless_met
    pub fn meets(&self, entity: &EntityInfo, key: &[ColumnName]) -> Option<Vec<Value>> {
        let deleted = entity.deleted_at.map(|place| entity.columns[place].name);
        let live = deleted.is_none_or(|deleted| match self.whole(deleted) {
            Some(at) => matches!(at, Expr::Value(Value::Null(_))),
            None => true,
        });
        if !live || !entity.is_unique(key) {
            return None;
        }
        let given = |column: &ColumnName| {
            let value = self.value(*column)?;
            value.unwritable().is_none().then(|| value.clone())
        };
        key.iter().map(given).collect()
    }

    /// What `rows`, each plain and setting the same columns, set each of them to.
    pub(crate) fn by_column(rows: &[&Self]) -> Vec<(ColumnName, Vec<Value>)> {
        let of_first = rows.first().into_iter().flat_map(|row| &row.changes);
        let mut lists: Vec<(ColumnName, Vec<Value>)> = of_first
            .map(|change| (change.column, Vec::with_capacity(rows.len())))
            .collect();
        for row in rows {
            for (at, change) in row.changes.iter().enumerate() {
                let Expr::Value(value) = &change.to else {
                    continue;
                };
                // Most often the rows say them in one order.
                let here = lists
                    .get(at)
                    .is_some_and(|(column, _)| *column == change.column);
                let list = match here {
                    true => lists.get_mut(at),
                    false => lists
                        .iter_mut()
                        .find(|(column, _)| *column == change.column),
                };
                if let Some((_, list)) = list {
                    list.push(value.clone());
                }
            }
        }
        lists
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

    /// What fills the row beside what its caller has `given`, over what is filled for them: a group is
    /// one value, and the members they leave out of it are null, but where a grant decides them.
    pub fn beside(&mut self, entity: &EntityInfo, given: &Self) {
        self.changes.retain(|filled| !given.gives(filled.column));
        let said = given.said(entity);
        for column in entity.columns {
            if !column.granted && said.contains(&column.field) && !given.gives(column.name) {
                self.fill(column.name, Value::Null(column.sql));
            }
        }
    }

    /// The whole row this is what its caller says of: beside it `beside`, then what `filled` fills by
    /// itself of the rest.
    pub fn completed(mut self, beside: &Self, filled: Self) -> Self {
        let left = |filled: &Change| !beside.gives(filled.column) && !self.gives(filled.column);
        let filled: Vec<Change> = filled.changes.into_iter().filter(left).collect();
        let filled = filled.into_iter().chain(beside.changes.iter().cloned());
        self.changes.extend(filled.map(|filled| Change {
            said: false,
            ..filled
        }));
        self
    }

    /// What it says of all but `columns`.
    pub fn without(mut self, columns: &[ColumnName]) -> Self {
        self.changes
            .retain(|change| !columns.contains(&change.column));
        self
    }

    /// What of it changes a row of `entity` that holds `held`, column by column: what is computed of it may, and
    /// what it says of a column `withheld` from its caller does, whatever that one holds.
    pub fn changing(
        mut self,
        entity: &EntityInfo,
        held: &[Value],
        withheld: &[ColumnName],
    ) -> Self {
        let stands = |change: &Change| match (&change.to, held.get(entity.place(change.column))) {
            (Expr::Value(to), Some(held)) => change.keys.is_empty() && alike(to, held),
            _ => false,
        };
        self.changes
            .retain(|change| withheld.contains(&change.column) || !stands(change));
        self
    }

    /// Why it is written to no row of `entity`, where it gives a column a value none holds.
    pub fn refused(&self, entity: &EntityInfo) -> Option<EngineError> {
        self.changes.iter().find_map(|change| {
            let Expr::Value(value) = &change.to else {
                return None;
            };
            let met = EngineError::met(ErrorClass::Unwritable, value.unwritable()?);
            Some(entity.unwritten(entity.place(change.column), &met))
        })
    }

    /// That each column of `entity` it sets whole to a value holds it as it is: the database rounds a
    /// number, and cuts the spaces a text ends with, in silence.
    pub fn fits(&self, entity: &EntityInfo) -> Result<(), EngineError> {
        for (place, column) in entity.columns.iter().enumerate() {
            let Some(size) = column.size else {
                continue;
            };
            if let Some(Expr::Value(value)) = self.whole(column.name)
                && !size.takes(value)
            {
                return Err(entity.unfit(place, size));
            }
        }
        Ok(())
    }

    /// Whether it sets `column`, or a place in it.
    pub fn gives(&self, column: ColumnName) -> bool {
        self.changes.iter().any(|change| change.column == column)
    }

    /// What it sets `column` to, where it sets it whole.
    pub(crate) fn whole(&self, column: ColumnName) -> Option<&Expr> {
        let whole = |change: &&Change| change.column == column && change.keys.is_empty();
        self.changes.iter().find(whole).map(|change| &change.to)
    }

    /// Whether its caller said something of `column`.
    pub(crate) fn says(&self, column: ColumnName) -> bool {
        let mut changes = self.changes.iter();
        changes.any(|change| change.said && change.column == column)
    }

    /// The value it sets `column` to, where its column holds it as it is: one that rounds may hold
    /// another.
    pub(crate) fn kept_as_given(&self, column: ColumnName) -> Option<&Value> {
        match self.whole(column)? {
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

    /// The columns of `entity` at `places` become the instant `now`.
    pub fn stamp(
        &mut self,
        entity: &EntityInfo,
        places: impl IntoIterator<Item = usize>,
        now: Timestamp,
    ) {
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

    /// Say in `asked` those of a row of `entity` a value it sets is computed from.
    pub(crate) fn asks(&self, entity: &'static EntityInfo, asked: &mut AskedColumns) {
        for change in &self.changes {
            let Change {
                column: _,
                keys: _,
                to,
                said: _,
            } = change;
            to.asks(entity, asked);
        }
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

    /// The fields of `entity` its caller said something of: a group is one value, said by any
    /// member of it.
    pub(crate) fn said(&self, entity: &EntityInfo) -> Vec<&'static str> {
        let said = |column: &&ColumnInfo| self.says(column.name);
        let said = entity.columns.iter().filter(said);
        said.map(|column| column.field).collect()
    }

    /// Of the columns an insert sets, those its caller chose: what they said, but the key, which
    /// addresses the row, save for a part of it that says whose the row is.
    pub fn chosen(&self, entity: &EntityInfo) -> Vec<ColumnName> {
        let (said, columns) = (self.said(entity), entity.columns.iter().enumerate());
        let chosen = columns.filter(|(place, column)| {
            (column.granted || !entity.key.contains(place)) && said.contains(&column.field)
        });
        chosen.map(|(_, column)| column.name).collect()
    }
}
