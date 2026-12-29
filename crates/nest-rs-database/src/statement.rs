//! [`Statement`] — what a lease runs.

use std::borrow::Cow;
use std::fmt;

use crate::engine_error::{At, EngineError, ErrorClass};
use crate::entity::EntityInfo;
use crate::inventory;
use crate::reference::Reference;
use crate::sql::quoted;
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
    /// Where the entity's columns start, where each row it answers holds them.
    pub(crate) read: Option<usize>,
    /// What each row it answers holds after them.
    pub(crate) beside: Vec<SqlType>,
    /// Whether it holds SQL written out, which may call what writes.
    pub(crate) calls: bool,
    /// The keys it gives a row, where it asks for what they point to.
    pub(crate) references: Vec<Reference>,
}

impl Binding {
    /// What each value of a row it answers is, in their order.
    pub(crate) fn answers(&self) -> impl Iterator<Item = SqlType> {
        let columns = self.read.map_or(&[][..], |_| self.entity.columns);
        let columns = columns.iter().map(|column| column.sql);
        columns.chain(self.beside.iter().copied())
    }

    /// That the value at `place` of a row it answers holds what nothing reads: never the value.
    pub(crate) fn unreadable(&self, place: usize, holds: impl fmt::Display) -> EngineError {
        if self.read.is_some() && place < self.entity.columns.len() {
            return self.entity.unreadable(place, holds);
        }
        let said = format!("what the statement computes beside a row holds {holds}");
        EngineError::met(ErrorClass::Unreadable, said)
    }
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

    /// Where its `character`th character starts, the first being 1.
    fn byte(&self, character: usize) -> usize {
        let byte = self.text.char_indices().nth(character.saturating_sub(1));
        byte.map_or(self.text.len(), |(byte, _)| byte)
    }

    /// `met`, naming the field of the column it points at, or the entity of the table.
    pub(crate) fn located(&self, met: EngineError) -> EngineError {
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
                let place = match bound.read.and_then(|read| at.checked_sub(read)) {
                    Some(at) => table::column_at(bound.entity, at),
                    None => written(&|mark| mark.text <= at),
                };
                let unreadable = place.map(|place| bound.entity.unreadable(place, "another type"));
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

    fn level(kind: Kind, operation: &'static str, text: String) -> Self {
        Self {
            text: Cow::Owned(text),
            ..Self::transaction(kind, operation, "")
        }
    }

    /// Its text, `$1` and on standing where a value is bound, each with its type:
    /// `$1::pg_catalog.int8`.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether it answers how many rows it wrote and how many of them are not kept, and none of
    /// the rows.
    pub(crate) fn tallies(&self) -> bool {
        let tally = |bound: &Binding| bound.read.is_none() && !bound.beside.is_empty();
        self.bound.as_ref().is_some_and(tally)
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
