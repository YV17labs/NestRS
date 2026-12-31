//! [`ReadableRows`] — what the database said of the rows read for one answer: whether its caller may read
//! each, where the row does not say it alone.

use std::any::TypeId;
use std::collections::HashMap;
#[cfg(feature = "postgres")]
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nest_rs_core::{AmbientValue, Continuation};

#[cfg(feature = "postgres")]
use crate::changeset::Changeset;
#[cfg(feature = "postgres")]
use crate::column_name::ColumnName;
#[cfg(feature = "postgres")]
use crate::entity::Entity;
#[cfg(feature = "postgres")]
use crate::key::Key;
#[cfg(feature = "postgres")]
use crate::statement::ReadFor;
#[cfg(feature = "postgres")]
use crate::value::Value;

/// The rows read for one answer, by the units and the blocks it opens, and what the database said of
/// each. Of all that was said of one, the last counts; and what is undone takes back that a row may be
/// read, where it is since that opened, and no refusal.
#[derive(Default)]
pub struct ReadableRows {
    #[cfg(feature = "postgres")]
    said: Mutex<HashMap<Whose, Said>>,
    /// Those of SeaORM it refused once, no other being withheld: so none is forgotten, and the answers
    /// of one unit share them.
    asked: Arc<Mutex<HashMap<AskedRow, Since>>>,
}

/// Since when its reader may read a row: none where the last said is that they may not.
type Since = Option<u64>;

/// Who reads a row, an ability by its id, and its entity.
#[cfg(feature = "postgres")]
type Whose = (u64, TypeId);

/// What it said of the rows of one entity to one reader.
#[cfg(feature = "postgres")]
struct Said {
    /// The columns their rules read.
    columns: Vec<ColumnName>,
    rows: HashMap<Held, Since>,
}

/// What a row holds in its key, then in each of these columns: one an app changed there, or built, is
/// another, of which nothing is known.
#[cfg(feature = "postgres")]
struct Held(Vec<Value>);

/// A row of SeaORM's, as one caller's rules were asked of it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AskedRow {
    /// The ability holding those rules, by its id.
    pub ability: u64,
    /// The row's entity.
    pub entity: TypeId,
    /// Its primary key, as its driver spells it.
    pub key: String,
}

/// How many rows an answer keeps past the statement that read them. Past that it forgets them all, and
/// each is refused until it is read again.
#[cfg(feature = "postgres")]
const KEPT: usize = 1 << 16;

/// Known wherever the unit goes on, as its caller's rules are: a reply is not always built where its
/// rows are read. Each unit of a connection learns its own, and a job answers no one.
impl AmbientValue for ReadableRows {
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        (!matches!(into, Continuation::Connection | Continuation::Envelope)).then_some(self)
    }
}

/// Those of the answer made here, which outside a unit is nobody's.
pub fn readable_rows() -> Option<Arc<ReadableRows>> {
    nest_rs_core::ambient::<ReadableRows>()
}

/// Run `fut` as part of the answer it runs in, or as one of its own where it runs in none.
pub(crate) fn learning<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    nest_rs_core::__private::with_ambient_from(|| readable_rows().unwrap_or_default(), fut)
}

/// Whether the database last said, in the unit running here, that `reader`, an ability by its id, may
/// read `row`: `None` where it was not asked of a row holding the same in its key and in the columns
/// the rules read.
#[cfg(feature = "postgres")]
pub fn readable<E: Entity>(reader: u64, row: &E) -> Option<bool> {
    let held = |columns: &[ColumnName]| Held::of(row, columns);
    readable_rows()?.readable((reader, E::info().id), &held)
}

/// A moment later than each it answered before.
pub(crate) fn now() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl ReadableRows {
    /// Those of an answer of its own, inside the unit running here.
    pub(crate) fn apart() -> Arc<Self> {
        let asked = readable_rows().map(|rows| Arc::clone(&rows.asked));
        Arc::new(Self {
            asked: asked.unwrap_or_default(),
            #[cfg(feature = "postgres")]
            said: Mutex::default(),
        })
    }

    /// Forget that each may be read which may since `opened`: what opened then is undone.
    pub(crate) fn undo(&self, opened: u64) {
        let forget = |since: &mut Since| *since = since.filter(|since| *since < opened);
        held(&self.asked).values_mut().for_each(forget);
        #[cfg(feature = "postgres")]
        for said in held(&self.said).values_mut() {
            said.rows.values_mut().for_each(forget);
        }
    }

    /// That the database said whether `row` may be read. One it never refused is shown unasked.
    pub fn keep_asked(&self, row: AskedRow, readable: bool) {
        let mut asked = held(&self.asked);
        if !readable {
            asked.insert(row, None);
        } else if let Some(since) = asked.get_mut(&row) {
            since.get_or_insert_with(now);
        }
    }

    /// Whether it last said that `row` may not be read.
    pub fn refuses(&self, row: &AskedRow) -> bool {
        held(&self.asked).get(row).is_some_and(Option::is_none)
    }

    /// Whether it never refused one, as most units end.
    pub fn refused_none(&self) -> bool {
        held(&self.asked).is_empty()
    }
}

fn held<T>(rows: &Mutex<T>) -> MutexGuard<'_, T> {
    rows.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(feature = "postgres")]
impl ReadableRows {
    /// That the database said whether the one `row` was read `for_whom` may read it.
    pub(crate) fn keep<E: Entity>(&self, for_whom: &ReadFor, row: &E, readable: bool) {
        if let Some(held) = Held::of(row, &for_whom.columns) {
            let whose = (for_whom.reader, E::info().id);
            self.hear(whose, &for_whom.columns, held, readable);
        }
    }

    fn hear(&self, whose: Whose, columns: &[ColumnName], row: Held, readable: bool) {
        let mut said = held(&self.said);
        let said = said.entry(whose).or_insert_with(|| Said {
            columns: columns.to_vec(),
            rows: HashMap::new(),
        });
        let since = said.rows.entry(row).or_default();
        *since = readable.then(|| since.unwrap_or_else(now));
    }

    /// Whether it last said that they may read the one `row` makes out in the columns their rules
    /// read.
    fn readable(&self, whose: Whose, row: &dyn Fn(&[ColumnName]) -> Option<Held>) -> Option<bool> {
        let said = held(&self.said);
        let said = said.get(&whose)?;
        said.rows.get(&row(&said.columns)?).map(Option::is_some)
    }

    /// Make room for the rows of one more statement.
    pub(crate) fn make_room(&self) {
        let mut said = held(&self.said);
        if said.values().map(|said| said.rows.len()).sum::<usize>() > KEPT {
            said.clear();
        }
    }
}

#[cfg(feature = "postgres")]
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

#[cfg(feature = "postgres")]
impl PartialEq for Held {
    fn eq(&self, other: &Self) -> bool {
        Key(&self.0) == Key(&other.0)
    }
}

#[cfg(feature = "postgres")]
impl Eq for Held {}

#[cfg(feature = "postgres")]
impl Hash for Held {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Key(&self.0).hash(state);
    }
}

#[cfg(all(test, feature = "postgres"))]
pub(crate) mod tests {
    use super::*;

    fn asked() -> AskedRow {
        AskedRow {
            ability: 1,
            entity: TypeId::of::<()>(),
            key: "0".to_owned(),
        }
    }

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
            (&[], &[true], Some(false)),
            (&[], &[true, false], Some(false)),
            (&[true], &[], Some(true)),
            (&[true], &[true], Some(true)),
            (&[true], &[false], Some(false)),
            (&[true], &[false, true], Some(false)),
            (&[false], &[], Some(false)),
            (&[false], &[true], Some(false)),
            (&[false, true], &[true], Some(true)),
        ] {
            let rows = ReadableRows::default();
            let told = |says: &bool| {
                rows.told(0, *says);
                rows.keep_asked(asked(), *says);
            };
            before.iter().for_each(told);
            let opened = now();
            since.iter().for_each(told);
            let last = since.last().or(before.last()).copied();
            // One of SeaORM's nobody refused is shown, whatever is known of it.
            let refused = !(before.iter().chain(since)).all(|says| *says);
            assert_eq!(rows.refused_none(), !refused);
            for known in [last, known] {
                assert_eq!(rows.known(0), known, "{before:?}, then {since:?}");
                let refuses = refused && known == Some(false);
                assert_eq!(
                    rows.refuses(&asked()),
                    refuses,
                    "{before:?}, then {since:?}"
                );
                rows.undo(opened);
            }
        }
    }

    #[test]
    fn an_answer_that_makes_room_keeps_what_seaorm_was_refused_alone() {
        let rows = ReadableRows::default();
        rows.keep_asked(asked(), false);
        let fill = |to| (0..to).for_each(|number| rows.told(number, number % 2 == 0));
        fill(KEPT);
        rows.make_room();
        assert_eq!((rows.known(0), rows.known(1)), (Some(true), Some(false)));
        fill(KEPT + 1);
        rows.make_room();
        assert_eq!((rows.known(0), rows.known(1)), (None, None));
        assert!(rows.refuses(&asked()));
    }
}
