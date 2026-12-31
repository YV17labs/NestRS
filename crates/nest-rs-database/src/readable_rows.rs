//! [`ReadableRows`] — what the database said of the rows a unit of work read: whether its caller may
//! read each, where the row does not say it alone.

use std::any::TypeId;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use nest_rs_core::{AmbientValue, Continuation};

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::entity::Entity;
use crate::key::Key;
use crate::statement::ReadFor;
use crate::value::Value;

/// The rows a unit read, and what the database said of each. A row is what it holds in its key and in
/// the columns the rules read, so one an app changed there, or built, is another, of which nothing is
/// known.
///
/// A block that can be undone holds its own over those of what it opens in. A refusal is told to both
/// as it is heard, since a row can leave a block that is undone, or cut; that a row may be read waits
/// for the block to be kept.
#[derive(Default)]
pub(crate) struct ReadableRows {
    said: Mutex<HashMap<(u64, TypeId), Said>>,
    /// Those of what the block they are of opens in.
    around: OnceLock<Arc<Self>>,
}

/// What it said of the rows of one entity to one reader.
struct Said {
    /// The columns their rules read.
    columns: Vec<ColumnName>,
    /// Whether they may read each.
    rows: HashMap<Held, bool>,
}

/// What a row holds in its key, then in each of these columns.
struct Held(Vec<Value>);

/// How many rows are kept past the statement that read them. Emptied, it knows none of them, and each
/// is refused until it is read again.
const KEPT: usize = 1 << 16;

/// Known wherever the unit goes on, as its caller's rules are: a reply is not always built where its
/// rows are read. Each unit of a connection learns its own, and a job answers no one.
impl AmbientValue for ReadableRows {
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        (!matches!(into, Continuation::Connection | Continuation::Envelope)).then_some(self)
    }
}

/// Those of the unit running here, which outside one are nobody's.
pub(crate) fn running() -> Option<Arc<ReadableRows>> {
    nest_rs_core::ambient::<ReadableRows>()
}

/// Whether the database said, in the unit running here, that `reader`, an ability by its id, may read
/// `row`: `None` where it was not asked of a row holding the same in its key and in the columns the
/// rules read.
pub fn readable<E: Entity>(reader: u64, row: &E) -> Option<bool> {
    running()?.readable(reader, row)
}

impl ReadableRows {
    /// That the database said whether the one `row` was read `for_whom` may read it.
    pub(crate) fn keep<E: Entity>(&self, for_whom: &ReadFor, row: &E, readable: bool) {
        if !readable && let Some(around) = self.around.get() {
            around.keep(for_whom, row, readable);
        }
        let Some(held) = Held::of(row, &for_whom.columns) else {
            return;
        };
        let mut said = self.said();
        let whose = (for_whom.reader, E::info().id);
        let said = said.entry(whose).or_insert_with(|| Said {
            columns: for_whom.columns.clone(),
            rows: HashMap::new(),
        });
        said.rows.insert(held, readable);
    }

    /// These, held over those of the unit running here.
    pub(crate) fn opened(self: &Arc<Self>) -> Arc<Self> {
        if let Some(around) = running() {
            self.around.get_or_init(|| around);
        }
        Arc::clone(self)
    }

    /// Hand them to those around them where their block is `kept`, or forget them: a row it opened is
    /// closed again.
    pub(crate) fn settle(&self, kept: bool) {
        let mut said = self.said();
        match self.around.get() {
            _ if !kept => said.clear(),
            None => {}
            Some(around) => {
                // Both are held: a task the block handed on finds each row in one of them.
                let mut around = around.said();
                for (whose, Said { columns, rows }) in said.drain() {
                    let whose = around.entry(whose).or_insert_with(|| Said {
                        columns,
                        rows: HashMap::new(),
                    });
                    whose.rows.extend(rows);
                }
            }
        }
    }

    /// Whether it said that `reader` may read `row`: `None` where nothing asked it of a row holding the
    /// same.
    fn readable<E: Entity>(&self, reader: u64, row: &E) -> Option<bool> {
        let said = self.said().get(&(reader, E::info().id)).and_then(|said| {
            let held = Held::of(row, &said.columns)?;
            said.rows.get(&held).copied()
        });
        said.or_else(|| self.around.get()?.readable(reader, row))
    }

    /// Make room for the rows of one more statement, here and around, where a block's refusals go too.
    pub(crate) fn make_room(&self) {
        if let Some(around) = self.around.get() {
            around.make_room();
        }
        let mut said = self.said();
        if said.values().map(|said| said.rows.len()).sum::<usize>() > KEPT {
            said.clear();
        }
    }

    fn said(&self) -> MutexGuard<'_, HashMap<(u64, TypeId), Said>> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Held {
    fn of<E: Entity>(row: &E, columns: &[ColumnName]) -> Option<Self> {
        let entity = E::info();
        let key = entity.key.iter().map(|place| entity.columns[*place].name);
        let mut read = Changeset::default();
        let held = key.chain(columns.iter().copied()).map(|name| {
            if !read.gives(name) {
                row.hold(name.field(), &mut read);
            }
            read.held(name).cloned()
        });
        held.collect::<Option<_>>().map(Self)
    }
}

impl PartialEq for Held {
    fn eq(&self, other: &Self) -> bool {
        Key(&self.0) == Key(&other.0)
    }
}

impl Eq for Held {}

impl Hash for Held {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Key(&self.0).hash(state);
    }
}
