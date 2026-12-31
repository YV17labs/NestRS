//! [`RowReader`] — one row, its values read by place: the fields of its entity, those of what was
//! added to it, then what its statement computes beside them.

use std::mem;

use crate::engine_error::EngineError;
use crate::entity::Entity;
use crate::loaded_rows::Following;
use crate::read_as::ReadAs;
use crate::readable_rows::readable_rows;
use crate::statement::{Binding, ReadFor, RelatedAt};
use crate::value::{ColumnType, Value};

/// The values of one row left to read.
pub struct RowReader<'r> {
    bound: &'r Binding,
    /// The place of the next one.
    place: usize,
    /// The place of the next row a relation reaches, among what the statement says of them.
    related: usize,
    values: &'r mut [Value],
    /// Its place among the rows it was answered with.
    row: usize,
    /// What was read apart for them.
    apart: &'r mut [Following],
    /// Whether another row reads it too.
    again: bool,
    /// For whom the next row of an entity is read, where it does not say that they may.
    read_for: Option<&'r ReadFor>,
}

impl<'r> RowReader<'r> {
    pub(crate) fn new(
        bound: &'r Binding,
        (row, values): (usize, &'r mut [Value]),
        apart: &'r mut [Following],
        again: bool,
    ) -> Self {
        Self {
            bound,
            place: 0,
            related: 0,
            values,
            row,
            apart,
            again,
            read_for: bound.read_for.as_ref(),
        }
    }

    /// The next row of `E`, what the database says of who may read it being kept for the unit running
    /// here.
    pub(crate) fn entity<E: Entity>(&mut self) -> Result<E, EngineError> {
        let Some(read) = self.read_for.take() else {
            return E::columns(self);
        };
        let row = E::columns(self)?;
        let readable = !read.asked || self.read()?;
        if let Some(rows) = readable_rows() {
            rows.keep(read, &row, readable);
        }
        Ok(row)
    }

    /// The next one, where it holds what a field of type `T` reads.
    pub fn read<T: ColumnType>(&mut self) -> Result<T, EngineError> {
        let place = self.place;
        let value = self.next().ok_or_else(|| "nothing".to_owned());
        let read = value.and_then(T::from_value);
        read.map_err(|holds| self.bound.unreadable(place, holds))
    }

    /// What the one `ahead` of the next holds, which stays to be read.
    pub fn held(&self, ahead: usize) -> Option<&Value> {
        self.values.get(self.place + ahead)
    }

    /// The next one, whatever it holds.
    pub fn value(&mut self) -> Result<Value, EngineError> {
        let place = self.place;
        let value = self.next();
        value.ok_or_else(|| self.bound.unreadable(place, "nothing"))
    }

    /// What it holds in its key, asked before it is read: a walk's alone tells it.
    pub fn key(&self) -> impl Iterator<Item = &Value> {
        self.bound.key.iter().filter_map(|place| self.held(*place))
    }

    /// Taken, unless another row reads it too.
    fn next(&mut self) -> Option<Value> {
        let value = self.values.get_mut(self.place);
        self.place += 1;
        value.map(|value| match self.again {
            true => value.clone(),
            false => mem::replace(value, Value::Bool(false)),
        })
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
        let bound = self.bound;
        let Some(RelatedAt::Joined {
            by,
            values,
            within,
            read_for,
        }) = bound.related.get(self.related)
        else {
            return Ok(self.apart(read, true)?.pop());
        };
        self.related += 1;
        // Null where no row is joined, while a value computed beside it may not be.
        if matches!(self.held(*by), Some(Value::Null(_))) {
            self.place += values;
            self.related += within;
            return Ok(None);
        }
        self.read_for = read_for.as_ref();
        read.read(self).map(Some)
    }

    /// The row that the next one, a link, points to, as `read` reads it.
    pub(crate) fn linked<L: Entity, R: 'static>(
        &mut self,
        read: &ReadAs<R>,
    ) -> Result<R, EngineError> {
        self.place += L::info().columns.len();
        let row = self.one(read)?;
        row.ok_or_else(|| self.bound.unreadable(self.place, "nothing"))
    }

    /// The link its values begin with, which stay to be read.
    pub(crate) fn link<L: Entity>(&mut self) -> Result<L, EngineError> {
        let place = mem::take(&mut self.place);
        let again = mem::replace(&mut self.again, true);
        let link = L::read(self);
        (self.place, self.again) = (place, again);
        link
    }

    /// The rows the next relation reaches, each as `read` reads it.
    pub(crate) fn many<R: 'static>(&mut self, read: &ReadAs<R>) -> Result<Vec<R>, EngineError> {
        self.apart(read, false)
    }

    /// The same, refused where they are several and there is `one` alone.
    fn apart<R: 'static>(&mut self, read: &ReadAs<R>, one: bool) -> Result<Vec<R>, EngineError> {
        let related = self.bound.related.get(self.related);
        let (Some(RelatedAt::Apart { place, keyed }), row) = (related, self.row) else {
            return Err(self.bound.unreadable(self.place, "nothing"));
        };
        self.related += 1;
        self.place += usize::from(*keyed);
        let apart = &mut self.apart[*place];
        let rows = apart.of(row, self.again, |row| read.read(row))?;
        if one && rows.len() > 1 {
            return Err(apart.entity().several());
        }
        Ok(rows)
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
