//! [`Parents`] — the rows that those of one call point to by one relation.

use std::sync::Arc;

/// The rows that those of one call point to by one relation, in turn.
pub struct Parents<T> {
    rows: Arc<Vec<T>>,
    /// How many of them are pointed to, the first ones.
    count: usize,
}

impl<T> Parents<T> {
    pub(super) fn new(rows: Arc<Vec<T>>, count: usize) -> Self {
        Self { rows, count }
    }

    /// The one that the row at `place` points to.
    pub fn at(&self, place: usize) -> &T {
        &self.rows[place % self.count]
    }
}
