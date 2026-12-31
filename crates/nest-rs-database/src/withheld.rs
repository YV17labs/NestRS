use std::any::TypeId;
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A row as one caller's rules were asked of it.
#[derive(PartialEq, Eq, Hash)]
pub struct AskedRow {
    /// The ability holding those rules, by its id.
    pub ability: u64,
    /// The row's entity.
    pub entity: TypeId,
    /// Its primary key, as its driver spells it.
    pub key: String,
}

/// The rows a unit reached by another action than `Read`, which the database said its caller may
/// not read, where their own columns do not say it: a reply built from one is refused.
#[derive(Default)]
pub struct WithheldRows(Mutex<HashSet<AskedRow>>);

impl WithheldRows {
    /// Keep what the database last said of `row`.
    pub fn keep(&self, row: AskedRow, readable: bool) {
        let mut rows = self.rows();
        if readable {
            rows.remove(&row);
        } else {
            rows.insert(row);
        }
    }

    /// Whether the database last said that `row` may not be read.
    pub fn holds(&self, row: &AskedRow) -> bool {
        self.rows().contains(row)
    }

    /// Whether it holds no row, which most units end by.
    pub fn is_empty(&self) -> bool {
        self.rows().is_empty()
    }

    fn rows(&self) -> MutexGuard<'_, HashSet<AskedRow>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
