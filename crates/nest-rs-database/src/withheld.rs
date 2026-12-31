use std::any::TypeId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// A row as one caller's rules were asked of it.
#[derive(Clone, PartialEq, Eq, Hash)]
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
///
/// A block that can be undone holds its own, over those of the unit it sits in. A refusal is
/// told to both as it is heard, since what was read or written can leave a block that is undone,
/// dropped, or still being committed. What takes one back waits for the block to be kept.
#[derive(Default)]
pub struct WithheldRows {
    /// Whether each may be read; outside a block, those that may not and no other.
    rows: Mutex<HashMap<AskedRow, bool>>,
    /// Those of the unit the block sits in.
    around: OnceLock<Arc<WithheldRows>>,
}

impl WithheldRows {
    /// Keep what the database last said of `row`.
    pub fn keep(&self, row: AskedRow, readable: bool) {
        match self.around.get() {
            Some(around) => {
                if !readable {
                    around.keep(row.clone(), false);
                }
                self.rows().insert(row, readable);
            }
            None if readable => {
                self.rows().remove(&row);
            }
            None => {
                self.rows().insert(row, false);
            }
        }
    }

    /// Whether the database last said that `row` may not be read.
    pub fn holds(&self, row: &AskedRow) -> bool {
        let readable = self.rows().get(row).copied();
        match (readable, self.around.get()) {
            (Some(readable), _) => !readable,
            (None, Some(around)) => around.holds(row),
            (None, None) => false,
        }
    }

    /// Whether it holds no row, which most units end by.
    pub fn is_empty(&self) -> bool {
        self.rows().is_empty() && self.around.get().is_none_or(|around| around.is_empty())
    }

    /// Hold these over `around`, those of the unit this block opens in.
    pub(crate) fn open_in(&self, around: Option<Arc<WithheldRows>>) {
        if let Some(around) = around {
            self.around.get_or_init(|| around);
        }
    }

    /// Hand these to the unit the block sits in where the block is `kept`, or forget them. A
    /// refusal is told again: a statement beside the block may have taken it back meanwhile.
    pub(crate) fn settle(&self, kept: bool) {
        let Some(around) = self.around.get() else {
            return;
        };
        // Held throughout: a task of the block finds each row in one or in the other.
        let mut rows = self.rows();
        for (row, readable) in rows.drain().filter(|_| kept) {
            around.keep(row, readable);
        }
    }

    fn rows(&self) -> MutexGuard<'_, HashMap<AskedRow, bool>> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
