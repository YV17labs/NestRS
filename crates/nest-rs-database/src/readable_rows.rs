//! [`ReadableRows`] — what the database said of the rows read for one answer: whether its caller may read
//! each, where the row does not say it alone.

use std::any::TypeId;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nest_rs_core::{AmbientValue, Continuation};

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::entity::Entity;
use crate::key::Key;
use crate::statement::ReadFor;
use crate::value::Value;

/// The rows read for one answer, by the units and the blocks it opens, and what the database said of
/// each. A row is what it holds in its key and in the columns the rules read, so one an app changed
/// there, or built, is another, of which nothing is known. Of all that was said of one, the last counts;
/// and what is undone takes back that a row may be read, where it is since that opened, and no refusal.
#[derive(Default)]
pub(crate) struct ReadableRows(Mutex<HashMap<Whose, Said>>);

/// Who reads a row, an ability by its id, and its entity.
type Whose = (u64, TypeId);

/// What it said of the rows of one entity to one reader.
struct Said {
    /// The columns their rules read.
    columns: Vec<ColumnName>,
    /// Since when their reader may read each: none where the last said is that they may not.
    rows: HashMap<Held, Option<u64>>,
}

/// What a row holds in its key, then in each of these columns.
struct Held(Vec<Value>);

/// How many rows an answer keeps past the statement that read them. Past that it forgets them all, and
/// each is refused until it is read again.
const KEPT: usize = 1 << 16;

/// Known wherever the unit goes on, as its caller's rules are: a reply is not always built where its
/// rows are read. Each unit of a connection learns its own, and a job answers no one.
impl AmbientValue for ReadableRows {
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        (!matches!(into, Continuation::Connection | Continuation::Envelope)).then_some(self)
    }
}

/// Those of the answer made here, which outside a unit is nobody's.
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
pub(crate) fn now() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl ReadableRows {
    /// That the database said whether the one `row` was read `for_whom` may read it.
    pub(crate) fn keep<E: Entity>(&self, for_whom: &ReadFor, row: &E, readable: bool) {
        if let Some(held) = Held::of(row, &for_whom.columns) {
            let whose = (for_whom.reader, E::info().id);
            self.hear(whose, &for_whom.columns, held, readable);
        }
    }

    fn hear(&self, whose: Whose, columns: &[ColumnName], held: Held, readable: bool) {
        let mut said = self.said();
        let said = said.entry(whose).or_insert_with(|| Said {
            columns: columns.to_vec(),
            rows: HashMap::new(),
        });
        let since = said.rows.entry(held).or_default();
        *since = readable.then(|| since.unwrap_or_else(now));
    }

    /// Forget each that may be read since `opened`: what opened then is undone.
    pub(crate) fn undo(&self, opened: u64) {
        let stands = |since: &mut Option<u64>| since.is_none_or(|since| since < opened);
        for said in self.said().values_mut() {
            said.rows.retain(|_, since| stands(since));
        }
    }

    /// Whether it last said that they may read the row `held` makes out in the columns their rules
    /// read.
    fn readable(&self, whose: Whose, held: &dyn Fn(&[ColumnName]) -> Option<Held>) -> Option<bool> {
        let said = self.said();
        let said = said.get(&whose)?;
        said.rows.get(&held(&said.columns)?).map(Option::is_some)
    }

    /// Make room for the rows of one more statement.
    pub(crate) fn make_room(&self) {
        let mut said = self.said();
        if said.values().map(|said| said.rows.len()).sum::<usize>() > KEPT {
            said.clear();
        }
    }

    fn said(&self) -> MutexGuard<'_, HashMap<Whose, Said>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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
pub(crate) mod tests {
    use super::*;

    fn whose() -> Whose {
        (1, TypeId::of::<()>())
    }

    fn row(number: usize) -> Held {
        Held(vec![Value::BigInt(number as i64)])
    }

    impl ReadableRows {
        /// That the database says of the row `number` whether it is `readable`.
        pub(crate) fn told(&self, number: usize, readable: bool) {
            self.hear(whose(), &[], row(number), readable);
        }

        /// What is known of it.
        pub(crate) fn known(&self, number: usize) -> Option<bool> {
            self.readable(whose(), &|_| Some(row(number)))
        }
    }

    #[test]
    fn what_is_undone_takes_back_the_row_it_opened_and_no_refusal() {
        for (before, since, known) in [
            (&[][..], &[][..], None),
            (&[], &[true], None),
            (&[], &[true, false], Some(false)),
            (&[true], &[], Some(true)),
            (&[true], &[true], Some(true)),
            (&[true], &[false], Some(false)),
            (&[true], &[false, true], None),
            (&[false], &[], Some(false)),
            (&[false], &[true], None),
        ] {
            let rows = ReadableRows::default();
            before.iter().for_each(|says| rows.told(0, *says));
            let opened = now();
            since.iter().for_each(|says| rows.told(0, *says));
            let last = since.last().or(before.last()).copied();
            assert_eq!(rows.known(0), last, "{before:?}, then {since:?}");
            rows.undo(opened);
            assert_eq!(rows.known(0), known, "{before:?}, then {since:?}, undone");
        }
    }

    #[test]
    fn an_answer_that_makes_room_knows_nothing_it_heard_before() {
        let rows = ReadableRows::default();
        let fill = |to| (0..to).for_each(|number| rows.told(number, number % 2 == 0));
        fill(KEPT);
        rows.make_room();
        assert_eq!((rows.known(0), rows.known(1)), (Some(true), Some(false)));
        fill(KEPT + 1);
        rows.make_room();
        assert_eq!((rows.known(0), rows.known(1)), (None, None));
    }
}
