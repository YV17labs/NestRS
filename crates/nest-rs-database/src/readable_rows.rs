//! [`ReadableRows`] — what the database said of the rows a unit of work read: whether its caller may
//! read each, where the row does not say it alone.

use std::any::TypeId;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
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
/// known. Of all that was said of one, the last counts.
///
/// A block that can be undone holds its own over those of what it opens in. A refusal is told to both
/// as it is heard, since a row can leave a block that is undone, or cut. That a row may be read waits
/// for the block to be kept, and takes back no refusal heard after it.
#[derive(Default)]
pub(crate) struct ReadableRows {
    said: Mutex<HashMap<Whose, Said>>,
    /// When some of its unit's were last forgotten, said by the unit's own: nothing heard before counts.
    forgotten: AtomicU64,
    /// Those of what the block they are of opens in.
    around: OnceLock<Arc<Self>>,
}

/// Who reads a row, an ability by its id, and its entity.
type Whose = (u64, TypeId);

/// What it said of the rows of one entity to one reader.
struct Said {
    /// The columns their rules read.
    columns: Vec<ColumnName>,
    rows: HashMap<Held, Heard>,
}

/// What a row holds in its key, then in each of these columns.
#[derive(Clone)]
struct Held(Vec<Value>);

/// Whether its reader may read a row, and when that was heard: the later is the greater.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Heard {
    at: u64,
    readable: bool,
}

/// How many rows a unit keeps past the statement that read them, and each block of it. Past that it
/// forgets them all, its blocks' too, and each is refused until it is read again.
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

/// Whether the database last said, in the unit running here, that `reader`, an ability by its id, may
/// read `row`: `None` where it was not asked of a row holding the same in its key and in the columns
/// the rules read.
pub fn readable<E: Entity>(reader: u64, row: &E) -> Option<bool> {
    let held = |columns: &[ColumnName]| Held::of(row, columns);
    running()?.readable((reader, E::info().id), &held)
}

/// A moment later than each it answered before.
fn now() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl ReadableRows {
    /// That the database said whether the one `row` was read `for_whom` may read it.
    pub(crate) fn keep<E: Entity>(&self, for_whom: &ReadFor, row: &E, readable: bool) {
        let Some(held) = Held::of(row, &for_whom.columns) else {
            return;
        };
        let whose = (for_whom.reader, E::info().id);
        let heard = Heard {
            at: now(),
            readable,
        };
        self.hear(whose, &for_whom.columns, held, heard);
    }

    fn hear(&self, whose: Whose, columns: &[ColumnName], held: Held, heard: Heard) {
        if !heard.readable
            && let Some(around) = self.around.get()
        {
            around.hear(whose, columns, held.clone(), heard);
        }
        let mut said = self.said();
        let said = said.entry(whose).or_insert_with(|| Said::to(columns));
        said.hear(held, heard);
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
                    let said = around.entry(whose).or_insert_with(|| Said::to(&columns));
                    for (held, mut heard) in rows {
                        // Told again: read beside the block, the row was as it stood before it.
                        if !heard.readable {
                            heard.at = now();
                        }
                        said.hear(held, heard);
                    }
                }
            }
        }
    }

    /// Whether it last said that they may read the row `held` makes out in the columns their rules
    /// read.
    fn readable(&self, whose: Whose, held: &dyn Fn(&[ColumnName]) -> Option<Held>) -> Option<bool> {
        let last = self.last(whose, held)?;
        (last.at > self.unit().forgotten.load(Ordering::Relaxed)).then_some(last.readable)
    }

    /// What was heard of it last: in a block, there, but for a refusal heard later around it.
    fn last(&self, whose: Whose, held: &dyn Fn(&[ColumnName]) -> Option<Held>) -> Option<Heard> {
        // Its own before those around, to which a block being kept hands them.
        let own = self.said().get(&whose).and_then(|said| {
            let held = held(&said.columns)?;
            said.rows.get(&held).copied()
        });
        let around = self
            .around
            .get()
            .and_then(|around| around.last(whose, held));
        let counts = |around: &Heard| own.is_none_or(|own| !around.readable && *around > own);
        around.filter(counts).or(own)
    }

    /// Make room for the rows of one more statement, here and around, where a block's refusals go too.
    pub(crate) fn make_room(&self) {
        if let Some(around) = self.around.get() {
            around.make_room();
        }
        let mut said = self.said();
        if said.values().map(|said| said.rows.len()).sum::<usize>() > KEPT {
            said.clear();
            self.unit().forgotten.fetch_max(now(), Ordering::Relaxed);
        }
    }

    /// Those of the unit itself, around every block of it.
    fn unit(&self) -> &Self {
        self.around.get().map_or(self, |around| around.unit())
    }

    fn said(&self) -> MutexGuard<'_, HashMap<Whose, Said>> {
        self.said.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Said {
    fn to(columns: &[ColumnName]) -> Self {
        Self {
            columns: columns.to_vec(),
            rows: HashMap::new(),
        }
    }

    fn hear(&mut self, held: Held, heard: Heard) {
        let last = self.rows.entry(held).or_insert(heard);
        *last = heard.max(*last);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// What the database says of the row numbered 0, to a statement of a block or to one beside it.
    #[derive(Clone, Copy, Debug)]
    enum Says {
        Inside(bool),
        Beside(bool),
    }
    use Says::{Beside, Inside};

    fn whose() -> Whose {
        (1, TypeId::of::<()>())
    }

    fn row(number: usize) -> Held {
        Held(vec![Value::BigInt(number as i64)])
    }

    impl ReadableRows {
        fn told(&self, number: usize, readable: bool) {
            let heard = Heard {
                at: now(),
                readable,
            };
            self.hear(whose(), &[], row(number), heard);
        }

        /// What is known of the one numbered 0.
        fn known(&self) -> Option<bool> {
            self.readable(whose(), &|_| Some(row(0)))
        }
    }

    /// A unit, and as many blocks open in it.
    fn opened<const N: usize>() -> (Arc<ReadableRows>, [ReadableRows; N]) {
        let unit = Arc::<ReadableRows>::default();
        let blocks = [(); N].map(|()| ReadableRows {
            around: Arc::clone(&unit).into(),
            ..ReadableRows::default()
        });
        (unit, blocks)
    }

    #[test]
    fn what_a_block_opens_takes_back_the_refusal_before_it_and_none_after() {
        for (says, kept, undone) in [
            (&[Inside(true), Beside(false)][..], false, false),
            (&[Beside(false), Inside(true)], true, false),
            (&[Beside(false), Inside(true), Beside(false)], false, false),
            (&[Inside(false), Beside(true)], false, true),
            (&[Inside(false), Beside(true), Inside(true)], true, true),
            (&[Inside(false), Beside(false), Inside(true)], true, false),
        ] {
            for (settles, known) in [(true, kept), (false, undone)] {
                let (unit, [block]) = opened();
                for says in says {
                    match *says {
                        Inside(readable) => block.told(0, readable),
                        Beside(readable) => unit.told(0, readable),
                    }
                }
                assert_eq!(block.known(), Some(kept), "in the block: {says:?}");
                block.settle(settles);
                assert_eq!(unit.known(), Some(known), "kept, {settles}: {says:?}");
            }
        }
    }

    /// As the row stood before what the first wrote was committed.
    #[test]
    fn what_a_block_opens_takes_back_no_refusal_another_is_kept_with() {
        let (unit, [closes, reads]) = opened();
        closes.told(0, false);
        reads.told(0, true);
        closes.settle(true);
        reads.settle(true);
        assert_eq!(unit.known(), Some(false));
    }

    #[test]
    fn a_unit_that_makes_room_knows_nothing_it_heard_before() {
        for in_the_block in [false, true] {
            let (unit, [block]) = opened();
            block.told(0, !in_the_block);
            unit.told(0, in_the_block);
            let filled = if in_the_block { &block } else { &unit };
            (1..=KEPT + 1).for_each(|number| filled.told(number, true));
            filled.make_room();
            assert_eq!(block.known(), None, "{in_the_block}");
            block.settle(true);
            assert_eq!(unit.known(), None, "{in_the_block}");
        }
    }
}
