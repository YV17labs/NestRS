//! [`RowReader`] — one row, its values read by place: the fields of its entity, then what its
//! statement computes beside them.

use std::vec;

use crate::engine::Answer;
use crate::engine_error::EngineError;
use crate::statement::Binding;
use crate::value::{ColumnType, Value};

/// What `read` makes of each row that `answer`, to a statement holding `bound`, is.
pub(crate) fn rows<T>(
    answer: Answer,
    bound: &Binding,
    mut read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
) -> Result<Vec<T>, EngineError> {
    let mut values = answer.values?.into_iter();
    let mut rows = Vec::new();
    while values.len() > 0 {
        rows.push(read(&mut RowReader {
            bound,
            place: 0,
            values: &mut values,
        })?);
    }
    Ok(rows)
}

/// The values of one row left to read.
pub struct RowReader<'r> {
    bound: &'r Binding,
    /// The place of the next one.
    place: usize,
    values: &'r mut vec::IntoIter<Value>,
}

impl RowReader<'_> {
    /// The next one, where it holds what a field of type `T` reads.
    pub fn read<T: ColumnType>(&mut self) -> Result<T, EngineError> {
        let place = self.place;
        self.place += 1;
        let value = self.values.next().ok_or_else(|| "nothing".to_owned());
        let read = value.and_then(T::from_value);
        read.map_err(|holds| self.bound.unreadable(place, holds))
    }

    /// The next one, whatever it holds.
    pub fn value(&mut self) -> Result<Value, EngineError> {
        let place = self.place;
        self.place += 1;
        let value = self.values.next();
        value.ok_or_else(|| self.bound.unreadable(place, "nothing"))
    }

    /// Whether its caller may leave the row as a write left it, which its statement judged beside
    /// its columns: it may, where nothing was asked of it.
    pub fn is_kept(&mut self) -> Result<bool, EngineError> {
        if self.place < self.bound.answers().count() {
            return self.read();
        }
        Ok(true)
    }

    /// Whether the next `count` columns are all null, read past where they are.
    pub(crate) fn passes_nulls(&mut self, count: usize) -> bool {
        let null = |value: &Value| matches!(value, Value::Null(_));
        let next = self.values.as_slice().get(..count);
        let nulls = next.is_some_and(|next| next.iter().all(null));
        if nulls {
            self.place += count;
            self.values.by_ref().take(count).for_each(drop);
        }
        nulls
    }
}
