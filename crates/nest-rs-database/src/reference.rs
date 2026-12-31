//! [`Reference`] — a key a write gives a row, and what the row it points to must meet.

use std::collections::HashSet;
use std::fmt;
use std::slice;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::engine_error::EngineError;
use crate::entity::EntityInfo;
use crate::erased_condition::ErasedCondition;
use crate::expression::Expr;
use crate::inventory::Pointer;
use crate::key::Key;
use crate::row_filter::{LIVE_ALONE, RowFilter};
use crate::sql::Sql;
use crate::table;
use crate::value::Value;

/// A key a write gives a row, and what the one it points to must meet.
#[derive(Clone)]
pub struct Reference {
    pub(crate) entity: &'static EntityInfo,
    /// The key's, among the columns of `entity`.
    pub(crate) place: usize,
    pub(crate) value: Value,
    /// The relation it is the key of, and the entity that one is of.
    pub(crate) by: Pointer,
    readable: ErasedCondition,
    /// Whether a row that holds it already may be given it, wherever it points.
    pub(crate) unchanged: bool,
}

/// What an upsert gives a new row, and the key by which it meets one instead.
pub(crate) type Upserted<'u> = (&'u Changeset, &'u [ColumnName]);

const COMPUTED: &str = "a key is checked as the value given, and this one is computed: give its \
                        value, or write it with `unscoped()`";

impl Reference {
    /// Those of what `changes` gives a row of `entity`, the one an `upsert` meets where one is said:
    /// every write of a row asks for them here.
    pub(crate) fn all(
        entity: &'static EntityInfo,
        filter: &RowFilter,
        changes: &Changeset,
        upsert: Option<Upserted<'_>>,
    ) -> Vec<Self> {
        let deleted = entity.deleted_at.map(|place| entity.columns[place].name);
        let deleted = deleted.and_then(|deleted| changes.whole(deleted));
        // One the database computes may be null.
        let stamped = matches!(deleted, Some(Expr::Value(at)) if !matches!(at, Value::Null(_)));
        let of = |&(place, by): &(usize, Pointer)| {
            let column = &entity.columns[place];
            let given = match changes.whole(column.name)? {
                // One that may be null and nobody said is given as a null.
                Expr::Given(other) => {
                    let mut columns = entity.columns.iter();
                    let null = columns.any(|column| column.nullable && column.name == *other);
                    let (insert, _) = upsert?;
                    (!null || insert.says(*other)).then(|| insert.whole(*other))??
                }
                given => given,
            };
            let value = match given {
                Expr::Value(Value::Null(_) | Value::Refused(..)) => return None,
                Expr::Value(value) => value.clone(),
                _ if filter.is_everyones() => return None,
                _ => Value::Refused(column.sql, COMPUTED),
            };
            let (target, found_by) = ((by.1.target)(), by.1.found_by().name);
            let itself = |found: &Expr| matches!(found, Expr::Value(found) if *found == value);
            // The row met holds the key that meets it.
            let own = match upsert {
                Some((insert, key)) if key == [found_by] => insert,
                _ => changes,
            };
            if target.table == entity.table && own.whole(found_by).is_some_and(itself) {
                return None;
            }
            let given = changes.says(column.name) || column.granted;
            let readable = (given && !filter.is_everyones())
                .then(|| filter.asks_of(target, column.name, &value))
                .flatten();
            // Its writer's to point to, a row that is there, as the foreign key says, may be deleted.
            let live = || target.deleted_at.is_some() && !stamped;
            let readable = readable.or_else(|| live().then(ErasedCondition::always))?;
            Some(Self {
                entity,
                place,
                value,
                by,
                readable,
                unchanged: false,
            })
        };
        table::keys(entity).iter().filter_map(of).collect()
    }

    /// Those asked alike for one column together, and the keys of each once.
    pub(crate) fn alike(references: impl IntoIterator<Item = Self>) -> Vec<(Self, Vec<Value>)> {
        let mut groups: Vec<(Self, Vec<Value>)> = Vec::new();
        for reference in references {
            let key = reference.value.clone();
            let alike = |(other, _): &&mut (Self, _)| {
                other.place == reference.place && other.readable == reference.readable
            };
            match groups.iter_mut().find(alike) {
                Some((_, keys)) => keys.push(key),
                None => groups.push((reference, vec![key])),
            }
        }
        for (_, keys) in &mut groups {
            let mut met = HashSet::with_capacity(keys.len());
            let first = |key| met.insert(Key(slice::from_ref(key)));
            let mut first = keys.iter().map(first).collect::<Vec<bool>>().into_iter();
            keys.retain(|_| first.next().unwrap_or_default());
        }
        groups
    }

    /// Its column.
    pub fn column(&self) -> ColumnName {
        self.entity.columns[self.place].name
    }

    /// That it points to no live row.
    pub fn missing(&self) -> EngineError {
        let (from, relation) = self.by;
        relation.missing(from)
    }

    /// The entity it points to.
    pub fn target(&self) -> &'static EntityInfo {
        (self.by.1.target)()
    }

    /// Write it, as the value its column takes.
    pub(crate) fn value(&self, sql: &mut Sql) {
        sql.writes(Some(self.place));
        sql.bind(self.value.clone());
        sql.writes(None);
    }

    /// Whether its writer may point to no row at all.
    pub fn reaches_none(&self) -> bool {
        self.readable.is_never()
    }

    /// The rows it may point to.
    pub(crate) fn reaches(&self) -> RowFilter {
        RowFilter::scoped(self.readable.clone(), LIVE_ALONE)
    }
}

/// The same row asked for, for the same column.
impl PartialEq for Reference {
    fn eq(&self, other: &Self) -> bool {
        self.place == other.place && self.value == other.value && self.readable == other.readable
    }
}

/// Its column alone: a key may be a value nobody is to read.
impl fmt::Debug for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reference({})", self.column())
    }
}
