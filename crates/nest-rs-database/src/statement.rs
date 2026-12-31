//! [`Statement`] — what a lease runs.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::column_name::ColumnName;
use crate::engine::Answer;
use crate::engine_error::{At, EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::inventory;
use crate::reference::Reference;
use crate::relation::Related;
use crate::row_filter::Reaches;
use crate::sql::{Row, quoted};
use crate::table;
use crate::value::{SqlType, Value};

/// One statement: its text, and the operation and the table its line and its metrics
/// name it by.
///
/// Every text of it is written in the source, and each value a caller holds is bound
/// beside it, so none can reach the text:
///
/// ```compile_fail,E0597
/// use nest_rs_database::__private::Statement;
///
/// let text = String::from("SELECT id FROM posts");
/// let _ = Statement::read("SELECT", Some("posts"), &text);
/// ```
///
/// ```
/// use nest_rs_database::__private::Statement;
///
/// let read = Statement::read("SELECT", Some("posts"), "SELECT id FROM posts");
/// assert_eq!(read.to_string(), "SELECT posts");
/// ```
#[derive(Clone, Debug)]
pub struct Statement {
    pub(crate) kind: Kind,
    pub(crate) operation: &'static str,
    pub(crate) collection: Option<&'static str>,
    pub(crate) text: Cow<'static, str>,
    /// What an entity's statement holds beside its text; `None` for one sent as it stands,
    /// its rows counted.
    pub(crate) bound: Option<Binding>,
}

/// What stands beside the text of a statement on an entity's table.
#[derive(Clone, Debug)]
pub(crate) struct Binding {
    /// The entity its rows are read into.
    pub(crate) entity: &'static EntityInfo,
    /// What is bound to `$1` and on.
    pub(crate) values: Vec<Value>,
    /// Where the text and the values of each column it writes start, in their order.
    pub(crate) written: Vec<Mark>,
    /// What each row it answers holds, one after the other.
    pub(crate) readings: Vec<Reading>,
    /// For whom each row of `entity` it answers is read, where the row does not say that they may.
    pub(crate) read_for: Option<ReadFor>,
    /// Where what a relation reaches is, each before what is read beside it.
    pub(crate) related: Vec<RelatedAt>,
    /// What is read in a statement of its own for the rows it answers, in the order they say.
    pub(crate) apart: Vec<ReadApart>,
    /// Whether it holds SQL written out, which may call what writes.
    pub(crate) calls: bool,
    /// The keys it gives a row, where it asks for what they point to.
    pub(crate) references: Vec<Reference>,
    /// Where each row it answers holds its key, in a walk.
    pub(crate) key: Vec<usize>,
    /// Whether it answers no row it wrote, but how many there are, first.
    pub(crate) tallied: bool,
}

impl Binding {
    /// Nothing yet, of a statement whose rows are read into `entity`.
    pub(crate) fn of(entity: &'static EntityInfo) -> Self {
        Self {
            entity,
            values: Vec::new(),
            written: Vec::new(),
            readings: Vec::new(),
            read_for: None,
            related: Vec::new(),
            apart: Vec::new(),
            calls: false,
            references: Vec::new(),
            key: Vec::new(),
            tallied: false,
        }
    }

    /// What each value of a row it answers is, in their order.
    pub(crate) fn answers(&self) -> impl Iterator<Item = SqlType> {
        self.readings.iter().flat_map(|read| {
            let (columns, computed) = match read {
                Reading::Columns { entity, places, .. } => (&entity.columns[places.clone()], None),
                Reading::Computed { sql, .. } => (&[][..], Some(*sql)),
            };
            columns.iter().map(|column| column.sql).chain(computed)
        })
    }

    /// That the value at `place` of a row it answers holds what nothing reads: never the value.
    pub(crate) fn unreadable(&self, place: usize, holds: impl fmt::Display) -> EngineError {
        let mut left = place;
        for read in &self.readings {
            match read {
                Reading::Columns { entity, places, .. } if left < places.len() => {
                    return entity.unreadable(places.start + left, holds);
                }
                Reading::Columns { places, .. } => left -= places.len(),
                Reading::Computed { .. } if left == 0 => break,
                Reading::Computed { .. } => left -= 1,
            }
        }
        incomputable(holds)
    }
}

/// That a value a statement computes holds what nothing reads: never the value.
pub(crate) fn incomputable(holds: impl fmt::Display) -> EngineError {
    let said = format!("what the statement computes holds {holds}");
    EngineError::met(ErrorClass::Unreadable, said)
}

/// What a row it answers holds next.
#[derive(Clone, Debug)]
pub(crate) enum Reading {
    /// Those of `entity` at `places`, which its text reads off `row` from `at` on.
    Columns {
        entity: &'static EntityInfo,
        places: Range<usize>,
        row: Row,
        at: usize,
    },
    /// One the statement computes, by what its text says `at` these places.
    Computed { sql: SqlType, at: Range<usize> },
}

impl Reading {
    /// Where its text starts.
    fn at(&self) -> usize {
        match self {
            Self::Columns { at, .. } => *at,
            Self::Computed { at, .. } => at.start,
        }
    }
}

/// For whom a row is read, where it does not say alone that they may read it.
#[derive(Clone, Debug)]
pub(crate) struct ReadFor {
    /// The id of their ability.
    pub(crate) reader: u64,
    /// The columns of the row that say, with what is not in it, whether they may.
    pub(crate) columns: Vec<ColumnName>,
    /// Whether the row says after its columns whether they may, its statement reaching others too: a
    /// null where it changed since that began.
    pub(crate) asked: bool,
    /// What it meets where they may.
    pub(crate) reaches: Reaches,
}

/// Where what a relation reaches from a row is.
#[derive(Clone, Debug)]
pub(crate) enum RelatedAt {
    /// In the row itself.
    Joined {
        /// How many values its columns take, and those of what is read beside it.
        values: usize,
        /// How many of these after it are read beside it, or beside one that is.
        within: usize,
        read_for: Option<ReadFor>,
    },
    /// In the statement [`ReadApart`] at `place`.
    Apart {
        place: usize,
        /// Whether the row holds here the key it goes by, which was not asked for.
        keyed: bool,
    },
}

/// What a statement of its own reads for the rows another answers.
#[derive(Clone, Debug)]
pub(crate) struct ReadApart {
    /// Where each of them holds the key it goes by.
    pub(crate) near: usize,
    pub(crate) related: Related,
    /// What the rows it reaches are held to.
    pub(crate) reaches: Reaches,
}

/// That what follows, in a text and in its values, is written into the column at `place`, or
/// into none.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    pub(crate) place: Option<usize>,
    pub(crate) text: usize,
    pub(crate) values: usize,
}

/// What the savepoint of an atomic block is named, its depth after it.
const LEVEL: &str = "nestrs_atomic_";

/// What a statement does to the transaction it runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Read,
    Write,
    Begin,
    Commit,
    Rollback,
    /// Opening, keeping and undoing one level of a transaction.
    Savepoint,
    Release,
    Undo,
}

impl Statement {
    /// One that changes nothing, so it may be sent again where its connection
    /// was lost: a `SELECT` calling `nextval` is a [`write`](Self::write).
    pub const fn read(
        operation: &'static str,
        collection: Option<&'static str>,
        text: &'static str,
    ) -> Self {
        Self {
            kind: Kind::Read,
            operation,
            collection,
            text: Cow::Borrowed(text),
            bound: None,
        }
    }

    /// Whether it may change what the database holds: a read may, by a function its SQL calls.
    pub(crate) fn may_write(&self) -> bool {
        match self.kind {
            Kind::Write => true,
            Kind::Read => self.bound.as_ref().is_some_and(|bound| bound.calls),
            _ => false,
        }
    }

    /// How many rows it inserted, changed or erased, by its `answer`.
    pub(crate) fn wrote(&self, answer: &Answer) -> u64 {
        let tallied = self.bound.as_ref().is_some_and(|bound| bound.tallied);
        match &answer.values {
            _ if self.kind != Kind::Write => 0,
            Ok(values) if tallied => match values.first() {
                Some(Value::BigInt(count)) => count.unsigned_abs(),
                _ => 0,
            },
            _ => answer.rows,
        }
    }

    /// Where its `character`th character starts, the first being 1.
    fn byte(&self, character: usize) -> usize {
        let byte = self.text.char_indices().nth(character.saturating_sub(1));
        byte.map_or(self.text.len(), |(byte, _)| byte)
    }

    /// `met`, naming the field of the column it points at, or the entity of the table; and what this
    /// was doing, where the server named nothing.
    pub(crate) fn located(&self, met: EngineError) -> EngineError {
        let doing = match self.operation {
            "SELECT" => "reading",
            _ => "writing to",
        };
        let met = met.doing(doing, self.collection);
        let Some((bound, at)) = self.bound.as_ref().zip(met.at) else {
            return met;
        };
        let written = |stands: &dyn Fn(&&Mark) -> bool| bound.written.iter().rfind(stands)?.place;
        match at {
            At::Value(at) => match written(&|mark| mark.values <= at) {
                Some(place) => {
                    let said = format!("`{}` is not written: {met}", bound.entity.field(place));
                    EngineError::met(met.class(), said)
                }
                None => met,
            },
            At::Table(at) => match inventory::standing_in(&self.text[self.byte(at)..]) {
                Some(entity) => {
                    let (name, table) = (entity.name, quoted(&entity.table.to_string()));
                    let said = format!("the entity `{name}` has no table {table} in the database");
                    EngineError::met(met.class(), said).under(met)
                }
                None => met,
            },
            At::Text(at) => {
                let at = self.byte(at);
                const ANOTHER: &str = "another type";
                let read = bound.readings.iter().rfind(|read| read.at() <= at);
                let unreadable = match read {
                    Some(Reading::Columns {
                        entity,
                        places,
                        row,
                        at: start,
                    }) => table::column_at((entity, places.clone()), (*row, *start), at)
                        .map(|place| entity.unreadable(place, ANOTHER)),
                    Some(Reading::Computed { at: text, .. }) => {
                        text.contains(&at).then(|| incomputable(ANOTHER))
                    }
                    None => written(&|mark| mark.text <= at)
                        .map(|place| bound.entity.unreadable(place, ANOTHER)),
                };
                match unreadable {
                    Some(unreadable) => unreadable.under(met),
                    None => met,
                }
            }
        }
    }

    /// One that changes rows, which the pool sends once whatever comes of it. It
    /// leaves nothing on the session the next caller is lent (no `SET`, no `LISTEN`),
    /// and commits nothing by itself where the server refuses it (no `CALL`, no `DO`
    /// that commits): sqlx sends some refused ones again (`.claude/upstream/sqlx.md`).
    pub const fn write(
        operation: &'static str,
        collection: Option<&'static str>,
        text: &'static str,
    ) -> Self {
        Self {
            kind: Kind::Write,
            operation,
            collection,
            text: Cow::Borrowed(text),
            bound: None,
        }
    }

    /// The one opening a transaction.
    pub const fn begin() -> Self {
        Self::transaction(Kind::Begin, "BEGIN", "BEGIN")
    }

    /// The one keeping what the transaction wrote, or refused.
    pub const fn commit() -> Self {
        // A server answers the `COMMIT` of a transaction that failed by undoing it, with no error,
        // and sqlx does not hand on its answer: a savepoint it refuses there, and where no
        // transaction stands.
        let text = "SAVEPOINT nestrs_commit; COMMIT";
        Self::transaction(Kind::Commit, "COMMIT", text)
    }

    /// The one undoing what the transaction wrote.
    pub const fn rollback() -> Self {
        Self::transaction(Kind::Rollback, "ROLLBACK", "ROLLBACK")
    }

    const fn transaction(kind: Kind, operation: &'static str, text: &'static str) -> Self {
        Self {
            kind,
            operation,
            collection: None,
            text: Cow::Borrowed(text),
            bound: None,
        }
    }

    /// The one opening the level `depth` of a transaction. Each depth has a name of its own:
    /// MariaDB forgets the savepoint an equal name was given before.
    pub(crate) fn savepoint(depth: usize) -> Self {
        Self::level(
            Kind::Savepoint,
            "SAVEPOINT",
            format!("SAVEPOINT {LEVEL}{depth}"),
        )
    }

    /// The one keeping what the level `depth` wrote, as far as its transaction does.
    pub(crate) fn release(depth: usize) -> Self {
        Self::level(
            Kind::Release,
            "RELEASE",
            format!("RELEASE SAVEPOINT {LEVEL}{depth}"),
        )
    }

    /// The one undoing what the level `depth` wrote, and ending it.
    pub(crate) fn undo(depth: usize) -> Self {
        let name = format!("{LEVEL}{depth}");
        let text = format!("ROLLBACK TO SAVEPOINT {name}; RELEASE SAVEPOINT {name}");
        Self::level(Kind::Undo, "ROLLBACK TO", text)
    }

    /// The one holding the name numbered `key` until its transaction ends, or, where it does not
    /// wait, holding it where no other does: it then answers a row.
    pub fn advisory_lock(key: i64, waits: bool) -> Self {
        let text = match waits {
            true => {
                format!("SELECT 1 FROM pg_catalog.pg_advisory_xact_lock('{key}'::pg_catalog.int8)")
            }
            false => format!(
                "SELECT 1 WHERE pg_catalog.pg_try_advisory_xact_lock('{key}'::pg_catalog.int8)"
            ),
        };
        Self::level(Kind::Read, "SELECT", text)
    }

    fn level(kind: Kind, operation: &'static str, text: String) -> Self {
        Self {
            text: Cow::Owned(text),
            ..Self::transaction(kind, operation, "")
        }
    }

    /// How many values each row it answers holds.
    pub(crate) fn width(&self) -> usize {
        self.bound
            .as_ref()
            .map_or(0, |bound| bound.answers().count())
    }

    /// Its text, `$1` and on standing where a value is bound, each with its type:
    /// `$1::pg_catalog.int8`.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The keys it gives a row, taken from it: where one points to no row it asked for, it wrote
    /// nothing.
    pub fn take_references(&mut self) -> Vec<Reference> {
        let bound = self.bound.as_mut();
        bound.map_or_else(Vec::new, |bound| std::mem::take(&mut bound.references))
    }

    /// The values bound, in the order of the text.
    pub fn values(&self) -> &[Value] {
        self.bound.as_ref().map_or(&[], |bound| &bound.values)
    }
}

/// Its operation, then its table: never its text.
impl fmt::Display for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.operation)?;
        self.collection
            .map_or(Ok(()), |collection| write!(f, " {collection}"))
    }
}
