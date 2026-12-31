//! [`Call`] — one call of a factory, in a test or in a seeder that is [`Seeding`], and [`RowSeed`],
//! what all that is made up of one row comes from.

use std::any::TypeId;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use aws_lc_rs::digest::{Context, SHA256};
use nest_rs_core::{AmbientValue, ambient};
use nest_rs_database::__private::{Key, Value};
use uuid::Builder;

/// How many rows a call makes at most, which parts the numbers of a call from those of the next.
pub(super) const MOST: usize = 1_000_000;

/// 2020-01-01, in milliseconds from 1970: since when the keys a factory gives say they are.
const SINCE: u64 = 1_577_836_800_000;

/// How many calls there were, by who made them and on which table.
#[derive(Default)]
struct Calls(Mutex<BTreeMap<String, u64>>);

impl Calls {
    const fn new() -> Self {
        Self(Mutex::new(BTreeMap::new()))
    }

    /// The number of the one that `whose` says, counted.
    fn next(&self, whose: &str) -> u64 {
        let mut calls = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let next = calls.entry(whose.to_owned()).or_default();
        let number = *next;
        *next += 1;
        number
    }
}

/// Those of the tests of this process, each told by its thread's name, which is its path.
static OF_TESTS: Calls = Calls::new();

/// The seeder that runs, and the calls it makes: a second run counts them from none.
pub(super) struct Seeding {
    name: &'static str,
    calls: Calls,
    /// The keys of the rows its calls answered, in their order, but those a factory made up.
    answered: Mutex<Vec<(TypeId, Vec<Value>)>>,
}

impl AmbientValue for Seeding {}

impl Seeding {
    pub(super) fn of(name: &'static str) -> Self {
        Self {
            name,
            calls: Calls::new(),
            answered: Mutex::default(),
        }
    }
}

/// One call of a factory: which test or which seeder makes it, on which table, and how many it made
/// there before.
pub(super) struct Call {
    /// All that tells its rows from another's, their places left to say.
    said: Context,
    number: u64,
    seeding: Option<Arc<Seeding>>,
}

impl Call {
    /// Whether no other call of its seeder answered the row of `entity` whose key is `held`, its own at
    /// `place`.
    pub(super) fn answers(&self, entity: TypeId, place: usize, held: Vec<Value>) -> bool {
        // No other call comes to a key made up for this one.
        let Some(seeding) = self
            .seeding
            .as_ref()
            .filter(|_| held != [self.row(place).key()])
        else {
            return true;
        };
        let answered = seeding.answered.lock();
        let mut answered = answered.unwrap_or_else(PoisonError::into_inner);
        let at = answered.binary_search_by(|(other, key)| {
            let other = other.cmp(&entity);
            other.then_with(|| Key(key).cmp(&Key(&held)))
        });
        at.map_err(|at| answered.insert(at, (entity, held)))
            .is_err()
    }

    /// Whether a seeder makes it, which runs again.
    pub(super) fn runs_again(&self) -> bool {
        self.seeding.is_some()
    }

    pub(super) fn on(table: impl fmt::Display) -> Self {
        let seeding = ambient::<Seeding>();
        let (whose, calls) = match &seeding {
            // No test is named so.
            Some(seeding) => (format!("seeder {}", seeding.name), &seeding.calls),
            None => {
                let test = thread::current().name().unwrap_or_default().to_owned();
                (test, &OF_TESTS)
            }
        };
        let whose = format!("{whose}\0{table}\0");
        let number = calls.next(&whose);
        let mut said = Context::new(&SHA256);
        said.update(whose.as_bytes());
        said.update(&number.to_be_bytes());
        Self {
            said,
            number,
            seeding,
        }
    }

    /// What the row at `place` comes from.
    pub(super) fn row(&self, place: usize) -> RowSeed {
        let place = place as u64;
        let mut said = self.said.clone();
        said.update(&place.to_be_bytes());
        let mut bytes = [0; 32];
        bytes.copy_from_slice(said.finish().as_ref());
        RowSeed {
            bytes,
            place,
            serial: self.number * MOST as u64 + place,
            seeder: self.seeding.as_ref().map(|seeding| seeding.name),
        }
    }
}

/// What all that is made up of one row comes from: the same names make the same row.
pub(super) struct RowSeed {
    pub(super) bytes: [u8; 32],
    place: u64,
    /// The number no other row has that its test, or its seeder, makes in its table.
    pub(super) serial: u64,
    pub(super) seeder: Option<&'static str>,
}

impl RowSeed {
    /// Its key, a v7 in the order of the rows of its call.
    pub(super) fn key(&self) -> Value {
        let mut chance = [0; 10];
        chance.copy_from_slice(&self.bytes[..10]);
        let key = Builder::from_unix_timestamp_millis(SINCE + self.place, &chance);
        Value::Uuid(key.into_uuid())
    }
}
