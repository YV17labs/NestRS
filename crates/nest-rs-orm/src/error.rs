//! [`RepoError`] — why `Repo` did not do what it was asked.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use nest_rs_core::error_message;
use nest_rs_database::__private::{EngineError, ErrorClass, UnitTurn, said_above_doubt};
use nest_rs_database::{AtomicError, UnhonouredError};

/// What a caller of `Repo` branches on: the class of a failure, said by the server's code and
/// the names it gave, never by a value a row holds.
#[derive(Clone, Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RepoError {
    /// The row a write addressed is gone, or outside the caller's scope: which of the two, its
    /// caller is never told. A line at `warn` says it of one that stands.
    #[error("the row is gone, or outside the caller's scope")]
    NotFound,
    /// The statement is not its caller's to send.
    ///
    /// A write sets a column no grant of theirs permits, leaves one they grant undecided, or would
    /// leave a row where their rules let none be. Nothing of it is kept, and its unit commits nothing
    /// after it.
    ///
    /// A statement, a read as a write, asks of the rows it finds a column that a `Read` grant of
    /// theirs leaves out: in a filter, an order, a chosen or a computed value, a key of a group, what
    /// a group adds up to, a relation it goes by, the value a write computes of its row, or the key an
    /// upsert meets a row by. Nothing is sent. The columns of a row answered whole are not asked, nor
    /// is the key of an entity, and `unscoped()` asks nothing of anyone.
    #[error("{}{}", of(*.row), uncovered(.columns))]
    #[non_exhaustive]
    Forbidden {
        /// The columns that say so, as their table names them: every one asked for and withheld; or, of
        /// those the write sets, the ones no grant permits or a rule reads, else those an insert leaves
        /// undecided. A rule reading others is said to the operator alone, so none is named where it
        /// reads none of those set, nor where no grant opens the entity.
        columns: Vec<String>,
        /// The place, counted from 0, of the row that says so, among those of an `insert_many`.
        row: Option<usize>,
    },
    /// A key the write gives points to no row its caller may read: one that is not there, that is
    /// deleted, or that a policy of theirs withholds, which of them they are never told. It is
    /// answered before any unique key of the row, and a line at `warn` tells the operator of a live
    /// row out of reach. A policy that itself holds the key to that value asks nothing of the row, but
    /// that it is live, and a write of `unscoped()` answers a
    /// [`ForeignKeyViolation`](Self::ForeignKeyViolation) in its place. Nothing of it is kept, and
    /// its unit commits nothing after it.
    #[error("{}{} to no row the caller may read", of(*.row), pointing(.columns))]
    #[non_exhaustive]
    UnknownReference {
        /// The keys that do, as their table names them.
        columns: Vec<String>,
        /// The place, counted from 0, of the row that gives them, among those of an `insert_many`.
        row: Option<usize>,
    },
    /// A unique key refused the write.
    #[error("{0}")]
    UniqueViolation(Diagnostics),
    /// A foreign key refused the write.
    #[error("{0}")]
    ForeignKeyViolation(Diagnostics),
    /// The transaction lost to a concurrent one, by a serialization failure or a deadlock: run
    /// again, it may succeed.
    ///
    /// So does a write that gives a key, and wrote no row though the key is one it may give: the
    /// row pointed to came back since. Nothing tells that from a `BEFORE` trigger that answers
    /// `NULL`, from row security that lets a row be read and not updated, or from an `expression!`
    /// that answers no row, and each of these three answers the same every time: bound the attempts.
    #[error("{0}")]
    SerializationFailure(Diagnostics),
    /// Another transaction holds the row or the table asked for, and nothing waits for it: `no_wait`
    /// says so, or the role's own `lock_timeout`.
    #[error("{0}")]
    Locked(Diagnostics),
    /// The server gave up on the statement, past its bound most often.
    #[error("{0}")]
    QueryCanceled(Diagnostics),
    /// The server refused a value: one its column does not hold, a null, or a check of its table. One
    /// past the size its field says is refused by the framework before it is sent, with no code.
    #[error("{0}")]
    Rejected(Diagnostics),
    /// Any other failure, said by its kind.
    #[error("{}{}", of(*.__row), .__said)]
    #[non_exhaustive]
    Other {
        /// What it is, as every reader prints it.
        #[doc(hidden)]
        __said: Arc<str>,
        /// The place of the row it is of, among those of a call.
        #[doc(hidden)]
        __row: Option<usize>,
        /// That what it wrote may stand all the same, where nothing answered its `COMMIT`.
        #[doc(hidden)]
        #[source]
        __in_doubt: Option<UnhonouredError>,
    },
}

/// The row a refusal is of, before it: Rust's own words for the place of one in the list given.
fn of(row: Option<usize>) -> String {
    row.map(|place| format!("rows[{place}]: "))
        .unwrap_or_default()
}

fn uncovered(columns: &[String]) -> String {
    let what = match columns {
        [] => "the row".to_owned(),
        columns => columns.join(", "),
    };
    format!("the caller's grants do not cover {what}")
}

fn pointing(columns: &[String]) -> String {
    let point = if columns.len() == 1 {
        "points"
    } else {
        "point"
    };
    format!("{} {point}", columns.join(", "))
}

impl RepoError {
    /// That `columns` are not the caller's to write.
    pub(crate) fn forbidden(columns: Vec<String>) -> Self {
        Self::Forbidden { columns, row: None }
    }

    /// The same, of the row at `place` among those of a call.
    pub(crate) fn of_row(mut self, place: usize) -> Self {
        if let Some(row) = self.row() {
            *row = Some(place);
        }
        self
    }

    /// The same, of the one that stood at `places` in the list its call was given.
    pub(crate) fn of_row_among(mut self, places: &[usize]) -> Self {
        if let Some(row) = self.row() {
            *row = row.and_then(|place| places.get(place).copied());
        }
        self
    }

    fn row(&mut self) -> Option<&mut Option<usize>> {
        Some(match self {
            Self::Forbidden { row, .. } | Self::UnknownReference { row, .. } => row,
            Self::UniqueViolation(met)
            | Self::ForeignKeyViolation(met)
            | Self::SerializationFailure(met)
            | Self::Locked(met)
            | Self::QueryCanceled(met)
            | Self::Rejected(met) => &mut met.row,
            Self::Other { __row, .. } => __row,
            Self::NotFound => return None,
        })
    }

    /// A failure no variant names.
    pub(crate) fn other(said: impl Into<Arc<str>>) -> Self {
        Self::Other {
            __said: said.into(),
            __row: None,
            __in_doubt: None,
        }
    }

    /// The same, `met` saying what it is: an edge looks its chain for a `COMMIT` in doubt.
    fn unnamed(met: &(dyn Error + 'static)) -> Self {
        match said_above_doubt(met) {
            Some(said) => Self::Other {
                __said: said.into(),
                __row: None,
                __in_doubt: Some(UnhonouredError::IN_DOUBT),
            },
            None => Self::other(error_message(met)),
        }
    }
}

impl From<EngineError> for RepoError {
    fn from(met: EngineError) -> Self {
        let said = |met| Diagnostics { met, row: None };
        match met.class() {
            ErrorClass::UniqueViolation => Self::UniqueViolation(said(met)),
            ErrorClass::ForeignKeyViolation => Self::ForeignKeyViolation(said(met)),
            ErrorClass::Conflict => Self::SerializationFailure(said(met)),
            ErrorClass::Contended => Self::Locked(said(met)),
            ErrorClass::Cancelled => Self::QueryCanceled(said(met)),
            ErrorClass::Rejected => Self::Rejected(said(met)),
            _ => Self::unnamed(&met),
        }
    }
}

/// An atomic block whose body speaks `RepoError`: what the database met settling it by its
/// class, that no unit runs as a statement says it, anything else as the block's failure.
impl From<AtomicError> for RepoError {
    fn from(met: AtomicError) -> Self {
        let met = match met {
            AtomicError::Database(source) => match source.downcast::<EngineError>() {
                Ok(engine) => return Self::from(*engine),
                Err(other) => AtomicError::Database(other),
            },
            AtomicError::Unsupported => return Self::from(UnitTurn::in_no_unit()),
            other => other,
        };
        Self::unnamed(&met)
    }
}

/// What a server reported of a failure beside its message: its code, and the names it gave.
#[derive(Clone, Debug)]
pub struct Diagnostics {
    met: EngineError,
    row: Option<usize>,
}

impl Diagnostics {
    /// The five-character SQLSTATE the server answered (`23505`), empty where it answered none.
    pub fn sqlstate(&self) -> &str {
        self.met.code().unwrap_or_default()
    }

    /// The constraint the server named: a unique key's, a foreign key's.
    pub fn constraint(&self) -> Option<&str> {
        self.met.constraint()
    }

    /// The table the server named.
    pub fn table(&self) -> Option<&str> {
        self.met.table()
    }

    /// The column the server named.
    pub fn column(&self) -> Option<&str> {
        self.met.column()
    }

    /// The place, counted from 0, of the row it is of, among those of an `insert_many`: none where
    /// the server refused several together, and names none.
    pub fn row(&self) -> Option<usize> {
        self.row
    }
}

impl fmt::Display for Diagnostics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", of(self.row), self.met)
    }
}

impl Error for Diagnostics {}

#[cfg(test)]
mod tests {
    use nest_rs_core::__private::{OpaqueCause, find_in_chain};
    use nest_rs_database::atomic;

    use super::*;

    #[test]
    fn a_commit_in_doubt_is_found_in_the_chain_and_said_once() {
        let doubt = UnhonouredError::IN_DOUBT;
        let hidden = OpaqueCause::because("the driver met", doubt);
        let retried = UnhonouredError::retryable("a conflict");
        for (met, said) in [
            (
                AtomicError::Database(Box::new(doubt)),
                "could not be settled",
            ),
            (
                AtomicError::Database(Box::new(hidden)),
                "could not be settled: the driver met",
            ),
        ] {
            let met = RepoError::from(met);
            assert_eq!(find_in_chain::<UnhonouredError>(&met), Some(&doubt));
            let said = format!("the atomic block {said}: {}", doubt.reason);
            assert_eq!(error_message(&met), said);
        }
        for (met, said) in [
            (
                AtomicError::Escaped,
                "the atomic block's executor outlived it",
            ),
            (
                AtomicError::Database(Box::new(retried)),
                "the atomic block could not be settled: a conflict",
            ),
        ] {
            let met = RepoError::from(met);
            assert!(met.source().is_none(), "{met:?}");
            assert_eq!(error_message(&met), said);
        }
    }

    #[tokio::test]
    async fn a_block_in_no_unit_says_what_a_statement_there_does() {
        let block = atomic(async { Ok::<_, RepoError>(()) }).await;
        let statement = UnitTurn::to_read().await.map(drop);
        let statement = RepoError::from(statement.expect_err("no unit runs"));
        assert!(statement.to_string().contains("App::system_unit"));
        let block = block.expect_err("no unit runs");
        assert_eq!(block.to_string(), statement.to_string());
    }
}
