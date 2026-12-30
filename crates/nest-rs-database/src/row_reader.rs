//! [`RowReader`] — one row, its values read by place: the fields of its entity, those of what was
//! added to it, then what its statement computes beside them.

use std::mem;

use crate::engine::Answer;
use crate::engine_error::EngineError;
use crate::read_as::ReadAs;
use crate::statement::Binding;
use crate::value::{ColumnType, Value};

/// What `read` makes of each row that `answer`, to a statement holding `bound`, is.
pub(crate) fn rows<T>(
    answer: Answer,
    bound: &Binding,
    mut read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
) -> Result<Vec<T>, EngineError> {
    let mut values = answer.values?;
    let width = bound.answers().count().max(1);
    let mut rows = Vec::with_capacity(values.len() / width);
    for values in values.chunks_mut(width) {
        rows.push(read(&mut RowReader {
            bound,
            place: 0,
            related: 0,
            values,
        })?);
    }
    Ok(rows)
}

/// The values of one row left to read.
pub struct RowReader<'r> {
    bound: &'r Binding,
    /// The place of the next one.
    place: usize,
    /// The place of the next row a relation reaches, among what the statement says of them.
    related: usize,
    values: &'r mut [Value],
}

impl RowReader<'_> {
    /// The next one, where it holds what a field of type `T` reads.
    pub fn read<T: ColumnType>(&mut self) -> Result<T, EngineError> {
        let place = self.place;
        let value = self.next().ok_or_else(|| "nothing".to_owned());
        let read = value.and_then(T::from_value);
        read.map_err(|holds| self.bound.unreadable(place, holds))
    }

    /// The next one, whatever it holds.
    pub fn value(&mut self) -> Result<Value, EngineError> {
        let place = self.place;
        let value = self.next();
        value.ok_or_else(|| self.bound.unreadable(place, "nothing"))
    }

    /// Each is read once, so it is taken.
    fn next(&mut self) -> Option<Value> {
        let value = self.values.get_mut(self.place);
        self.place += 1;
        value.map(|value| mem::replace(value, Value::Bool(false)))
    }

    /// Whether its caller may leave the row as a write left it, which its statement judged beside
    /// its columns: it may, where nothing was asked of it.
    pub fn is_kept(&mut self) -> Result<bool, EngineError> {
        if self.place < self.values.len() {
            return self.read();
        }
        Ok(true)
    }

    /// The row the next relation reaches, as `read` reads it, where there is one.
    pub(crate) fn one<R: 'static>(&mut self, read: &ReadAs<R>) -> Result<Option<R>, EngineError> {
        let Some(at) = self.bound.related.get(self.related) else {
            return Err(self.bound.unreadable(self.place, "nothing"));
        };
        self.related += 1;
        // Its key is never null, which it was found by.
        if self.passes_nulls(at.values) {
            self.related += at.within;
            return Ok(None);
        }
        read.read(self).map(Some)
    }

    /// Whether the next `count` columns are all null, read past where they are.
    pub(crate) fn passes_nulls(&mut self, count: usize) -> bool {
        let null = |value: &Value| matches!(value, Value::Null(_));
        let next = self.values.get(self.place..self.place + count);
        let nulls = next.is_some_and(|next| next.iter().all(null));
        if nulls {
            self.place += count;
        }
        nulls
    }
}
