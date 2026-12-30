//! [`Column`] — a column of an entity, which a condition and an order are written on.

use std::fmt;
use std::marker::PhantomData;

use crate::column_name::ColumnName;
use crate::entity::Entity;

/// The column of `E` its field of type `T` is read from.
pub struct Column<E, T> {
    pub(crate) name: ColumnName,
    of: PhantomData<fn() -> (E, T)>,
}

impl<E, T> Column<E, T> {
    pub(crate) const fn of(name: ColumnName) -> Self {
        Self {
            name,
            of: PhantomData,
        }
    }

    /// The column `name`, which `#[entity]` alone writes, having checked it.
    #[doc(hidden)]
    pub const fn __nestrs_named(name: &'static str) -> Self {
        Self::of(ColumnName::new(name))
    }
}

impl<E: Entity, T> Column<E, T> {
    /// Its place among the columns of its entity.
    pub fn place(self) -> usize {
        E::info().place(self.name)
    }
}

impl<E, T> Clone for Column<E, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E, T> Copy for Column<E, T> {}

impl<E, T> fmt::Debug for Column<E, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Column").field(&self.name).finish()
    }
}
