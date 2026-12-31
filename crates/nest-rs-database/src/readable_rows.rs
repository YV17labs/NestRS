//! [`ReadableRows`] — what the database said of the rows read for one answer: whether its caller may read
//! each, where the row does not say it alone.

use std::any::TypeId;
use std::collections::HashMap;
#[cfg(feature = "postgres")]
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nest_rs_core::{AmbientValue, Continuation, ambient};

use crate::block::Within;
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

/// What the database said of the rows read for one answer, by the units and the blocks it opens.
#[derive(Default)]
pub(crate) struct RowNotes {
    #[cfg(feature = "postgres")]
    said: Mutex<HashMap<Whose, Said>>,
    /// Of those of SeaORM it refused once, no other being withheld: so none is forgotten, and the answers
    /// of one unit share them.
    asked: Arc<Mutex<HashMap<AskedRow, Heard>>>,
}

/// What it said of one: the blocks a "no" was heard in, and each "yes" since the last.
#[derive(Default)]
struct Heard {
    no: Vec<Within>,
    yes: Vec<Yes>,
}

struct Yes {
    by: Within,
    /// The blocks that ran beside it, of each "no" before it, which it takes nothing back of.
    beside: Vec<Within>,
}

impl Heard {
    /// A "yes" is known in the block it was heard in, and beside it once that is kept; a "no" everywhere, at
    /// once, but by a "yes" its block ran beside, as long as it does.
    fn is_readable(&self, here: &Within) -> bool {
        self.yes.iter().any(|yes| {
            let known = !yes.by.is_undone() && yes.by.beside(here).is_none();
            known && (yes.beside.iter()).all(|no| no.stays_beside(&yes.by, here))
        })
    }

    fn hear(&mut self, here: &Within, readable: bool) {
        if !readable {
            self.no.retain(|no| no.beside(here).is_some());
            self.no.push(here.clone());
            self.yes.clear();
        } else if !self.is_readable(here) {
            let yes = Yes {
                by: here.clone(),
                beside: self.no.iter().filter_map(|no| no.beside(here)).collect(),
            };
            self.yes.retain(|yes| !yes.by.is_undone());
            // One for most rows, and an answer keeps many.
            self.yes.reserve_exact(1);
            self.yes.push(yes);
        }
    }
}

/// Who reads a row, an ability by its id, and its entity.
#[cfg(feature = "postgres")]
type Whose = (u64, TypeId);

/// What it said of the rows of one entity to one reader.
#[cfg(feature = "postgres")]
struct Said {
    /// The columns their rules read.
    columns: Vec<ColumnName>,
    rows: HashMap<Held, Heard>,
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
impl AmbientValue for RowNotes {
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        (!matches!(into, Continuation::Connection | Continuation::Envelope)).then_some(self)
    }
}

impl RowNotes {
    /// Those of the answer made here, or of one that starts here.
    pub(crate) fn here() -> Arc<Self> {
        ambient().unwrap_or_default()
    }

    /// Those of an answer of its own, inside the unit running here.
    pub(crate) fn apart() -> Arc<Self> {
        Arc::new(Self {
            #[cfg(feature = "postgres")]
            said: Mutex::default(),
            asked: Arc::clone(&Self::here().asked),
        })
    }
}

/// Run `fut` as part of the answer it runs in, or as one of its own where it runs in none.
pub(crate) fn learning<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    nest_rs_core::__private::with_ambient_from(RowNotes::here, fut)
}

/// The rows read for the answer made here, as the block running here knows them.
#[derive(Default)]
pub struct ReadableRows {
    notes: Arc<RowNotes>,
    here: Within,
}

/// Those of the answer made here, which outside a unit is nobody's.
pub fn readable_rows() -> Option<ReadableRows> {
    ambient().map(|notes| ReadableRows {
        notes,
        here: Within::here(),
    })
}

/// Whether the database last said, in the unit running here, that `reader`, an ability by its id, may
/// read `row`: `None` where it was not asked of a row holding the same in its key and in the columns
/// the rules read.
#[cfg(feature = "postgres")]
pub fn readable<E: Entity>(reader: u64, row: &E) -> Option<bool> {
    let held = |columns: &[ColumnName]| Held::of(row, columns);
    readable_rows()?.readable((reader, E::info().id), &held)
}

impl ReadableRows {
    /// That the database said whether `row` may be read. One it never refused is shown unasked.
    pub fn keep_asked(&self, row: AskedRow, readable: bool) {
        let mut asked = held(&self.notes.asked);
        if !readable {
            asked.entry(row).or_default().hear(&self.here, false);
        } else if let Some(heard) = asked.get_mut(&row) {
            heard.hear(&self.here, true);
        }
    }

    /// Whether it last said that `row` may not be read.
    pub fn refuses(&self, row: &AskedRow) -> bool {
        let asked = held(&self.notes.asked);
        (asked.get(row)).is_some_and(|heard| !heard.is_readable(&self.here))
    }

    /// Whether it never refused one, as most units end.
    pub fn refused_none(&self) -> bool {
        held(&self.notes.asked).is_empty()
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
        let mut said = held(&self.notes.said);
        let said = said.entry(whose).or_insert_with(|| Said {
            columns: columns.to_vec(),
            rows: HashMap::new(),
        });
        let heard = said.rows.entry(row).or_default();
        heard.hear(&self.here, readable);
    }

    /// Whether it last said that they may read the one `row` makes out in the columns their rules
    /// read.
    fn readable(&self, whose: Whose, row: &dyn Fn(&[ColumnName]) -> Option<Held>) -> Option<bool> {
        let said = held(&self.notes.said);
        let said = said.get(&whose)?;
        let heard = said.rows.get(&row(&said.columns)?)?;
        Some(heard.is_readable(&self.here))
    }

    /// Make room for the rows of one more statement.
    pub(crate) fn make_room(&self) {
        let mut said = held(&self.notes.said);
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

    #[derive(Clone, Copy, Debug)]
    enum Step {
        /// What the database says of the row to the block at this place.
        Says(usize, bool),
        /// That it ends, and whether it is kept.
        Ends(usize, bool),
    }

    /// What a row is by all the `steps` taken, at each of three places and the blocks around each, the
    /// innermost first.
    struct Told<'a> {
        steps: &'a [Step],
        around: [&'a [usize]; 3],
    }

    impl Told<'_> {
        fn ended(&self, block: usize, by: usize) -> Option<bool> {
            self.steps[..by].iter().find_map(|step| match step {
                Step::Ends(ended, kept) if *ended == block => Some(*kept),
                _ => None,
            })
        }

        /// The blocks `heard` is in and `here` is not, of those that ran still `by` that step.
        fn beside(&self, heard: usize, here: usize, by: usize) -> impl Iterator<Item = &usize> {
            let blocks = self.around[heard].iter();
            let runs = move |block: &&usize| self.ended(**block, by).is_none();
            (blocks.filter(runs)).filter(move |block| !self.around[here].contains(block))
        }

        /// A "yes" shows it but beside a block that runs, or where one was undone, until the next "no". It
        /// answers no "no" a block beside it heard: that block knows it, and everyone once one ended.
        fn is_shown(&self, here: usize) -> bool {
            let refused = |steps: &[Step], heard: &dyn Fn(usize) -> bool| {
                let no = |step: &Step| matches!(step, Step::Says(at, false) if heard(*at));
                steps.iter().any(no)
            };
            let now = self.steps.len();
            self.steps.iter().enumerate().any(|(when, step)| {
                let Step::Says(at, true) = *step else {
                    return false;
                };
                let undone = |block: &usize| self.ended(*block, now) == Some(false);
                let known = |block: &usize| {
                    self.ended(*block, now).is_some() || self.around[here].contains(block)
                };
                !self.around[at].iter().any(undone)
                    && self.beside(at, here, now).next().is_none()
                    && !refused(&self.steps[when..], &|_| true)
                    && !refused(&self.steps[..when], &|no| {
                        self.beside(no, at, when).any(known)
                    })
            })
        }
    }

    /// Whatever is said, and whatever is kept, in up to `DEEP` steps: by a unit, a block of it, and
    /// another in that block, beside it, outside every one as a batch or a unit on the pool is, or a unit
    /// of its own.
    #[test]
    fn a_row_is_shown_by_a_yes_known_where_it_is_shown_that_answers_each_no() {
        const DEEP: usize = 5;
        for around in [
            [&[0][..], &[1, 0], &[2, 1, 0]],
            [&[0], &[1, 0], &[2, 0]],
            [&[0], &[1, 0], &[]],
            [&[0], &[1, 0], &[2]],
        ] {
            let mut runs = vec![Vec::new()];
            while let Some(steps) = runs.pop() {
                let told = Told {
                    steps: &steps,
                    around,
                };
                holds(&told);
                if steps.len() == DEEP {
                    continue;
                }
                let runs_still = |block: &usize| told.ended(*block, steps.len()).is_none();
                for at in (0..3).filter(|at| around[*at].iter().all(runs_still)) {
                    let says = [Step::Says(at, true), Step::Says(at, false)];
                    let ends = [Step::Ends(at, true), Step::Ends(at, false)];
                    // The unit ends last, and a block after each it holds.
                    let holds =
                        (at + 1..3).any(|in_it| around[in_it].contains(&at) && runs_still(&in_it));
                    let ends = ends
                        .into_iter()
                        .filter(|_| !holds && around[at].contains(&at));
                    runs.extend(says.into_iter().chain(ends).map(|step| {
                        let mut steps = steps.clone();
                        steps.push(step);
                        steps
                    }));
                }
            }
        }
    }

    /// That the notes of both ORMs say of the row what `told` does.
    fn holds(told: &Told<'_>) {
        let (unit, a_unit) = Within::default().opening();
        let (block, a_block) = unit.opening();
        let (last, another) = match told.around[2] {
            [_, 1, ..] => block.opening(),
            [2] => Within::default().opening(),
            _ => unit.opening(),
        };
        let last = match told.around[2] {
            [] => Within::default(),
            _ => last,
        };
        let blocks = [a_unit, a_block, another];
        let notes = Arc::<RowNotes>::default();
        let rows = [unit, block, last].map(|here| ReadableRows {
            notes: Arc::clone(&notes),
            here,
        });
        let mut refused = false;
        for step in told.steps {
            match *step {
                Step::Says(at, readable) => {
                    refused |= !readable;
                    rows[at].told(0, readable);
                    rows[at].keep_asked(asked(), readable);
                }
                Step::Ends(at, kept) => blocks[at].settle(kept),
            }
        }
        let said = |step: &Step| matches!(step, Step::Says(..));
        let said = told.steps.iter().any(said);
        for (here, rows) in rows.iter().enumerate() {
            let shown = told.is_shown(here);
            let steps = told.steps;
            assert_eq!(rows.known(0), said.then_some(shown), "{here}, {steps:?}");
            // One of SeaORM's nobody refused is shown, whatever is known of it.
            let refuses = refused && !shown;
            assert_eq!(rows.refuses(&asked()), refuses, "{here}, {steps:?}");
            assert_eq!(rows.refused_none(), !refused);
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
