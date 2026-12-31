//! [`EngineError`] — why the database, or the way to it, did not answer.

use std::borrow::Cow;
use std::error::Error;
use std::fmt;

use crate::error::UnhonouredError;

/// What a failure is, whichever engine met it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorClass {
    /// No connection could be opened.
    Unreachable,
    /// The server is not the one the URL names, or its certificate not trusted.
    Tls,
    /// The server does not let the user in.
    Credentials,
    /// The server holds no database by that name.
    UnknownDatabase,
    /// The server has no connection left.
    TooManyConnections,
    /// A pooler refuses a setting the connection opens with.
    Pooler,
    /// The server lets a statement run past the pool's bound.
    Unbounded,
    /// The server is older than the oldest the framework runs on.
    TooOld,
    /// No connection of the pool's came free in time.
    Exhausted,
    /// Its unit of work runs one statement at a time, and another kept the turn too long: it was
    /// never sent, and undoes nothing.
    NoTurn,
    /// The pool is closed.
    Closed,
    /// The connection was lost before the answer came.
    ConnectionLost,
    /// The answer did not come in time.
    Unanswered,
    /// Nothing says whether the `COMMIT` was made: what it wrote may stand.
    InDoubt,
    /// An earlier refusal undid the transaction, which keeps nothing.
    TransactionAborted,
    /// Another transaction met this one, which starts over: two serializable ones no order
    /// explains, or two waiting for each other.
    Conflict,
    /// The server gave up on it, at its bound or because an operator asked it to.
    Cancelled,
    /// No unit of work of this pool's runs here.
    NoUnit,
    /// A column holds what its field does not read.
    Unreadable,
    /// A value is one no column holds, and its statement was never sent.
    Unwritable,
    /// The statement holds more than the server takes at once, and was never sent.
    TooLarge,
    /// Another session holds what it asks for, or was changing it.
    Contended,
    /// Another row holds the same values of a key no two do.
    UniqueViolation,
    /// A row points to none, or one still points to the row deleted.
    ForeignKeyViolation,
    /// A value is one its column, or a check of its table, does not take.
    Rejected,
    /// The server refused it, and its code says why.
    Refused,
}

impl ErrorClass {
    /// Whether the same thing asked again later may be answered.
    pub fn may_clear(self) -> bool {
        matches!(
            self,
            Self::Unreachable
                | Self::TooManyConnections
                | Self::Exhausted
                | Self::NoTurn
                | Self::ConnectionLost
                | Self::Unanswered
                | Self::Contended
                | Self::Conflict
                | Self::Cancelled
        )
    }
}

/// What the database, or the way to it, answered in place of what it was asked:
/// never a value a row holds, nor a credential.
#[derive(Clone, Debug)]
pub struct EngineError {
    class: ErrorClass,
    code: Option<Box<str>>,
    names: Box<Names>,
    said: Cow<'static, str>,
    pub(crate) at: Option<At>,
}

/// What of the schema a server names in a refusal: never a value a row holds.
#[derive(Clone, Debug, Default)]
pub(crate) struct Names {
    pub(crate) constraint: Option<Box<str>>,
    pub(crate) table: Option<Box<str>>,
    pub(crate) column: Option<Box<str>>,
}

/// Where in a statement a refusal points, which [`Statement::located`] makes a field.
///
/// [`Statement::located`]: crate::statement::Statement::located
#[derive(Clone, Copy, Debug)]
pub(crate) enum At {
    /// So many characters into its text, the first being 1.
    Text(usize),
    /// The same, where the name of a table that is not there starts.
    Table(usize),
    /// At the value bound there, the first being 0.
    Value(usize),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said)
    }
}

impl Error for EngineError {
    /// What an edge looks a chain for, never to run the same thing twice.
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        (self.class == ErrorClass::InDoubt).then_some(&UnhonouredError::IN_DOUBT)
    }
}

impl EngineError {
    /// What was met on the way to the server's answer, or in its place.
    pub(crate) fn met(class: ErrorClass, said: impl Into<Cow<'static, str>>) -> Self {
        Self {
            class,
            code: None,
            names: Box::default(),
            said: said.into(),
            at: None,
        }
    }

    /// What the server refused under `code`, then `rest`: what more may be said.
    pub(crate) fn refused(class: ErrorClass, code: &str, rest: &str) -> Self {
        let said = format!("database error {code}{rest}");
        Self {
            class,
            code: Some(code.into()),
            names: Box::default(),
            said: said.into(),
            at: None,
        }
    }

    /// The same, `names` being what the server named.
    pub(crate) fn naming(self, names: Names) -> Self {
        Self {
            names: Box::new(names),
            ..self
        }
    }

    /// The same, met by a statement `doing` something to `table`, where the server refused it and
    /// named nothing. What it refused may be another's: a sequence, a table a trigger writes.
    pub(crate) fn doing(self, doing: &str, table: Option<&str>) -> Self {
        let names = &self.names;
        let named = names.constraint.is_some() || names.table.is_some() || names.column.is_some();
        let refused = self.code.is_some() && self.class != ErrorClass::ConnectionLost;
        match table {
            Some(table) if refused && !named => Self {
                said: format!("{}, {doing} {table:?}", self.said).into(),
                ..self
            },
            _ => self,
        }
    }

    /// The same, pointing `at` a part of its statement.
    pub(crate) fn pointing(self, at: At) -> Self {
        Self {
            at: Some(at),
            ..self
        }
    }

    /// The same, met by a `COMMIT` that may have been made.
    pub(crate) fn in_doubt(self) -> Self {
        Self {
            class: ErrorClass::InDoubt,
            ..self
        }
    }

    /// `self`, under the server's code of `met`.
    pub(crate) fn under(self, met: Self) -> Self {
        Self {
            code: met.code,
            ..self
        }
    }

    pub(crate) fn unanswered() -> Self {
        Self::met(
            ErrorClass::Unanswered,
            "the database did not answer in time",
        )
    }

    pub(crate) fn closed() -> Self {
        Self::met(ErrorClass::Closed, "the pool is closed")
    }

    /// What kind of failure it is.
    pub fn class(&self) -> ErrorClass {
        self.class
    }

    /// The server's own code, a SQLSTATE on Postgres (`23505`).
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// The constraint the server named.
    pub fn constraint(&self) -> Option<&str> {
        self.names.constraint.as_deref()
    }

    /// The table the server named.
    pub fn table(&self) -> Option<&str> {
        self.names.table.as_deref()
    }

    /// The column the server named.
    pub fn column(&self) -> Option<&str> {
        self.names.column.as_deref()
    }
}
