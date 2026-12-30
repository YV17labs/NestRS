//! [`LoadedRows`] — the rows a statement answered, and what was read apart for them.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::engine_error::EngineError;
use crate::entity::EntityInfo;
use crate::relation::Related;
use crate::row_filter::RowFilter;
use crate::row_reader::RowReader;
use crate::statement::Statement;
use crate::value::Value;

/// The rows `statement` answered.
pub(crate) struct LoadedRows {
    statement: Arc<Statement>,
    /// How many values each holds.
    width: usize,
    /// Their values, row by row.
    values: Vec<Value>,
    /// What was read for them, a relation after the other.
    apart: Vec<Following>,
}

impl LoadedRows {
    pub(crate) fn new(
        statement: Arc<Statement>,
        values: Vec<Value>,
        apart: Vec<Following>,
    ) -> Self {
        Self {
            width: statement.width(),
            statement,
            values,
            apart,
        }
    }

    /// What `read` makes of each of them.
    pub(crate) fn all<T>(
        mut self,
        read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
    ) -> Result<Vec<T>, EngineError> {
        let count = self.values.len() / self.width.max(1);
        self.read(0..count, false, read)
    }

    /// What `read` makes of those at `places`, their values copied where they are read `again`.
    pub(crate) fn read<T>(
        &mut self,
        places: impl ExactSizeIterator<Item = usize>,
        again: bool,
        mut read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
    ) -> Result<Vec<T>, EngineError> {
        let Some(bound) = &self.statement.bound else {
            return Ok(Vec::new());
        };
        let width = self.width;
        let mut rows = Vec::with_capacity(places.len());
        for row in places {
            let values = &mut self.values[row * width..(row + 1) * width];
            let mut reader = RowReader::new(bound, (row, values), &mut self.apart, again);
            rows.push(read(&mut reader)?);
        }
        Ok(rows)
    }
}

/// What is asked for others: the keys they hold, and the statement reading the rows of each.
pub(crate) struct Follow {
    entity: &'static EntityInfo,
    /// The place of the column a row of it is reached by.
    far: usize,
    /// Where each row it answers says the key it is reached from: in that column, or after all of
    /// its own where it was chosen for that key.
    from: usize,
    keys: Keys,
    statement: Arc<Statement>,
    sent: bool,
}

impl Follow {
    /// The rows that `related` reaches from the values `held` and `filter` does.
    pub(crate) fn new<'v>(
        related: Related,
        filter: RowFilter,
        held: impl Iterator<Item = &'v Value>,
    ) -> Self {
        let (keys, entity) = (Keys::of(held), (related.target)());
        let (far, chosen) = (entity.place(related.far), related.asked.counts_off());
        let sent = !keys.each.is_empty() && !filter.is_never();
        let statement = Statement::rows_by_keys(related, filter, keys.each.clone());
        Self {
            entity,
            far,
            from: if chosen { statement.width() - 1 } else { far },
            sent,
            statement: Arc::new(statement),
            keys,
        }
    }

    pub(crate) fn statement(&self) -> &Arc<Statement> {
        &self.statement
    }

    /// Its statement: none where there is no key, or where no rule opens the entity to its reader.
    pub(crate) fn sent(&self) -> Option<&Arc<Statement>> {
        self.sent.then_some(&self.statement)
    }

    /// The rows its statement answered, and what was read apart for them.
    pub(crate) fn answered(
        self,
        values: Vec<Value>,
        apart: Vec<Following>,
    ) -> Result<Following, EngineError> {
        let (keys, statement) = (self.keys, self.statement);
        let places: HashMap<_, _> = keys.each.iter().map(Key).zip(0..).collect();
        let mut groups = vec![Vec::new(); keys.each.len()];
        for (row, values) in values.chunks(statement.width().max(1)).enumerate() {
            // The server found it equal to a key: one Rust does not is of no row rather than lost.
            let place = places.get(&Key(&values[self.from]));
            let place = place.ok_or_else(|| self.entity.unreadable(self.far, UNEQUAL))?;
            groups[*place].push(row);
        }
        drop(places);
        Ok(Following {
            entity: self.entity,
            rows: LoadedRows::new(statement, values, apart),
            keys,
            groups,
        })
    }
}

const UNEQUAL: &str = "one the database finds equal to a key looked for and Rust does not: give \
                       it a deterministic collation";

/// The rows read for others, those of one key a group.
pub(crate) struct Following {
    entity: &'static EntityInfo,
    rows: LoadedRows,
    keys: Keys,
    /// The places of the rows of each key, in the order they came.
    groups: Vec<Vec<usize>>,
}

impl Following {
    /// What each of them is of.
    pub(crate) fn entity(&self) -> &'static EntityInfo {
        self.entity
    }

    /// What `read` makes of those read for the row at `row`, which is read `again` or not.
    pub(crate) fn of<T>(
        &mut self,
        row: usize,
        again: bool,
        read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
    ) -> Result<Vec<T>, EngineError> {
        let Some(key) = self.keys.of[row] else {
            return Ok(Vec::new());
        };
        let again = again || self.keys.shared[key];
        self.rows
            .read(self.groups[key].iter().copied(), again, read)
    }
}

/// The keys that rows hold.
#[derive(Default)]
struct Keys {
    /// Each of them once.
    each: Vec<Value>,
    /// Which of them each row holds, where it holds one.
    of: Vec<Option<usize>>,
    /// Whether several rows hold it, of each.
    shared: Vec<bool>,
}

impl Keys {
    fn of<'v>(held: impl Iterator<Item = &'v Value>) -> Self {
        let (mut keys, mut places) = (Self::default(), HashMap::new());
        for value in held {
            if matches!(value, Value::Null(_)) {
                keys.of.push(None);
                continue;
            }
            let next = keys.each.len();
            let place = *places.entry(Key(value)).or_insert(next);
            if place == next {
                keys.each.push(value.clone());
                keys.shared.push(false);
            } else {
                keys.shared[place] = true;
            }
            keys.of.push(Some(place));
        }
        keys
    }
}

/// A key, equal to another where the database finds it so.
struct Key<'v>(&'v Value);

impl Key<'_> {
    /// A label is read as a text.
    fn text(&self) -> Option<&str> {
        match self.0 {
            Value::Text(held) => Some(held),
            Value::Label(_, held) => Some(held),
            _ => None,
        }
    }
}

impl PartialEq for Key<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self.text(), other.text()) {
            (Some(held), Some(other)) => held == other,
            _ => self.0 == other.0,
        }
    }
}

/// None is a NaN, which no column is given.
impl Eq for Key<'_> {}

impl Hash for Key<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self.0 {
            Value::SmallInt(held) => held.hash(state),
            Value::Int(held) => held.hash(state),
            Value::BigInt(held) => held.hash(state),
            Value::Uuid(held) => held.hash(state),
            Value::Numeric(held) => held.hash(state),
            Value::Date(held) => held.hash(state),
            Value::Timestamp(held) => held.hash(state),
            Value::Bytes(held) => held.hash(state),
            Value::Inet(held) => held.hash(state),
            Value::Bool(held) => held.hash(state),
            Value::Time(held) => held.hash(state),
            Value::LocalDateTime(held) => held.hash(state),
            // The zero below zero is the other one.
            Value::Real(held) => (held + 0.0).to_bits().hash(state),
            Value::Double(held) => (held + 0.0).to_bits().hash(state),
            Value::Text(_) | Value::Label(..) => self.text().hash(state),
            // No key of a relation is one.
            Value::Null(_) | Value::Json(_) | Value::List(..) | Value::Refused(..) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::hash_map::DefaultHasher;

    use super::*;
    use crate::value::SqlType;

    fn hashed(value: Value) -> u64 {
        let mut state = DefaultHasher::new();
        Key(&value).hash(&mut state);
        state.finish()
    }

    /// Of one hash, the keys of a load would each be compared with every other.
    #[test]
    fn two_keys_of_any_type_are_told_apart_by_their_hashes() {
        let time = |text: &str| Value::Time(text.parse().expect("a time"));
        let local = |text: &str| Value::LocalDateTime(text.parse().expect("a time"));
        for (one, other) in [
            (time("21:15:00"), time("21:15:01")),
            (local("2026-12-30T21:15:00"), local("2026-12-30T21:15:01")),
            (Value::Bool(true), Value::Bool(false)),
            (Value::Real(1.5), Value::Real(2.5)),
            (Value::Double(1.5), Value::Double(-1.5)),
            (Value::Text("a".into()), Value::Text("b".into())),
        ] {
            assert_ne!(hashed(one.clone()), hashed(other), "{:?}", one.sql());
        }
        assert_eq!(hashed(Value::Double(0.0)), hashed(Value::Double(-0.0)));
        assert_eq!(hashed(Value::Real(0.0)), hashed(Value::Real(-0.0)));
        let label = Value::Label(SqlType::Text, "calm");
        assert_eq!(hashed(label), hashed(Value::Text("calm".into())));
    }
}
