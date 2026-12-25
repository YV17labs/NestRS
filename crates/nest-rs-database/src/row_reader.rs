//! [`RowReader`] — one row, its columns read by place into the fields of its entity.

use std::vec;

use crate::engine::Answer;
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::value::{ColumnType, Value};

/// What `read` makes of each row of `entity` that `answer` holds.
pub(crate) fn rows<T>(
    answer: Answer,
    entity: &'static EntityInfo,
    mut read: impl FnMut(&mut RowReader<'_>) -> Result<T, EngineError>,
) -> Result<Vec<T>, EngineError> {
    let mut values = answer.values?.into_iter();
    let mut rows = Vec::new();
    while values.len() > 0 {
        rows.push(read(&mut RowReader::new(entity, &mut values))?);
    }
    Ok(rows)
}

/// The columns of one row left to read, in the order of the entity's fields.
pub struct RowReader<'r> {
    entity: &'static EntityInfo,
    /// The place of the next column.
    place: usize,
    values: &'r mut vec::IntoIter<Value>,
}

impl<'r> RowReader<'r> {
    /// The next row of `entity` among `values`.
    fn new(entity: &'static EntityInfo, values: &'r mut vec::IntoIter<Value>) -> Self {
        Self {
            entity,
            place: 0,
            values,
        }
    }

    /// The next column, where it holds what a field of type `T` reads.
    pub fn read<T: ColumnType>(&mut self) -> Result<T, EngineError> {
        let place = self.place;
        self.place += 1;
        let value = self.values.next().ok_or_else(|| "nothing".to_owned());
        let read = value.and_then(T::from_value);
        read.map_err(|holds| self.entity.unreadable(place, holds))
    }

    /// What its statement computes beside its columns, read after them.
    pub(crate) fn beside<T: ColumnType>(&mut self) -> Result<T, EngineError> {
        let value = self.values.next().ok_or_else(|| "nothing".to_owned());
        value.and_then(T::from_value).map_err(|holds| {
            let said = format!("what a statement computes beside a row holds {holds}");
            EngineError::met(ErrorClass::Unreadable, said)
        })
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
