//! [`Column`] — a column of an entity, which a condition and an order are written on.

use std::fmt;
use std::marker::PhantomData;

/// The column of `E` its field of type `T` is read from.
pub struct Column<E, T> {
    pub(crate) name: &'static str,
    of: PhantomData<fn() -> (E, T)>,
}

/// The column `name`, which `#[entity]` alone writes, having checked it.
pub const fn column<E, T>(name: &'static str) -> Column<E, T> {
    Column {
        name,
        of: PhantomData,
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
