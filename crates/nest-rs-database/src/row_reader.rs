//! [`RowReader`] — one row, its columns read by place into the fields of its entity.

use std::vec;

use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::{EntityInfo, Held};
use crate::value::Value;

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

    /// The next column, where it holds what `held` says a field of type `T` reads.
    pub fn read<T>(&mut self, held: &Held<T>) -> Result<T, EngineError> {
        let place = self.place;
        self.place += 1;
        let reads = self.entity.columns[place].sql;
        let holds = match self.values.next().map(held.read) {
            Some(Ok(value)) => return Ok(value),
            Some(Err(Value::Null(sql))) if sql == reads => "null",
            Some(Err(other)) => other.sql().word(),
            None => "nothing",
        };
        Err(EngineError::met(
            ErrorClass::Unreadable,
            format!("{}, and its column holds {holds}", self.entity.reads(place)),
        ))
    }
}
