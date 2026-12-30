//! [`LoadedRows`] — the rows a statement answered, and what was read apart for them.

use std::collections::HashMap;
use std::sync::Arc;

use uuid::Uuid;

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
    keys: Keys,
    statement: Arc<Statement>,
    sent: bool,
}

impl Follow {
    /// The rows that `related` reaches from the values `held` and `filter` does.
    pub(crate) fn new<'v>(
        related: Related,
        filter: &RowFilter,
        held: impl Iterator<Item = &'v Value>,
    ) -> Self {
        let (keys, each) = Keys::of(held);
        Self {
            entity: (related.target)(),
            keys,
            sent: !each.is_empty() && !filter.is_never(),
            statement: Arc::new(Statement::rows_by_keys(related, filter, each)),
        }
    }

    pub(crate) fn statement(&self) -> &Arc<Statement> {
        &self.statement
    }

    /// Its statement: none where there is no key, or where no rule opens the entity to its reader.
    pub(crate) fn sent(&self) -> Option<&Arc<Statement>> {
        self.sent.then_some(&self.statement)
    }

    /// The rows its statement answered, each saying last which of the keys it is for, and what was
    /// read apart for them.
    pub(crate) fn answered(self, values: Vec<Value>, apart: Vec<Following>) -> Following {
        let (keys, statement) = (self.keys, self.statement);
        let mut groups = vec![Vec::new(); keys.shared.len()];
        for (row, values) in values.chunks(statement.width().max(1)).enumerate() {
            if let Some(Value::BigInt(place)) = values.last()
                && let Ok(place) = usize::try_from(*place)
                && let Some(group) = groups.get_mut(place.wrapping_sub(1))
            {
                group.push(row);
            }
        }
        Following {
            entity: self.entity,
            rows: LoadedRows::new(statement, values, apart),
            keys,
            groups,
        }
    }
}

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
    /// Which of them each row holds, where it holds one.
    of: Vec<Option<usize>>,
    /// Whether several rows hold it, of each.
    shared: Vec<bool>,
}

impl Keys {
    /// Those `held`, and each once.
    fn of<'v>(held: impl Iterator<Item = &'v Value>) -> (Self, Vec<Value>) {
        let (mut keys, mut each) = (Self::default(), Vec::new());
        let mut places = HashMap::new();
        for value in held {
            if matches!(value, Value::Null(_)) {
                keys.of.push(None);
                continue;
            }
            let next = each.len();
            let hashed = Hashed::of(value);
            let place = hashed.map_or(next, |hashed| *places.entry(hashed).or_insert(next));
            if place == next {
                each.push(value.clone());
                keys.shared.push(false);
            } else {
                keys.shared[place] = true;
            }
            keys.of.push(Some(place));
        }
        (keys, each)
    }
}

/// A key as two rows are told to hold one: any other than these is asked for once for each row
/// holding it.
#[derive(PartialEq, Eq, Hash)]
enum Hashed<'v> {
    Whole(i64),
    Uuid(Uuid),
    Text(&'v str),
}

impl<'v> Hashed<'v> {
    fn of(value: &'v Value) -> Option<Self> {
        Some(match value {
            Value::SmallInt(whole) => Self::Whole(i64::from(*whole)),
            Value::Int(whole) => Self::Whole(i64::from(*whole)),
            Value::BigInt(whole) => Self::Whole(*whole),
            Value::Uuid(id) => Self::Uuid(*id),
            Value::Text(text) => Self::Text(text),
            _ => return None,
        })
    }
}
