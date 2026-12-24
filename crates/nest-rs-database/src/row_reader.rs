//! [`RowReader`] — one row, its columns read by place into the fields of its entity.

use std::vec;

use crate::engine_error::EngineError;
use crate::entity::EntityInfo;
use crate::value::{ColumnType, Value};

/// The columns of one row left to read, in the order of the entity's fields.
pub struct RowReader<'r> {
    entity: &'static EntityInfo,
    /// The place of the next column.
    place: usize,
    values: &'r mut vec::IntoIter<Value>,
}

impl<'r> RowReader<'r> {
    /// The next row of `entity` among `values`.
    pub(crate) fn new(entity: &'static EntityInfo, values: &'r mut vec::IntoIter<Value>) -> Self {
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
