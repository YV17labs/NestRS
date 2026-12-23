//! [`Statement`] — what a lease runs.

use std::fmt;

/// One statement, every part of it written in the source: its text, and the
/// operation and the table its line and its metrics name it by.
///
/// No text built at runtime is taken, so no value a caller holds can reach one:
///
/// ```compile_fail,E0308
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
#[derive(Clone, Copy, Debug)]
pub struct Statement {
    pub(crate) kind: Kind,
    pub(crate) operation: &'static str,
    pub(crate) collection: Option<&'static str>,
    pub(crate) text: &'static str,
}

/// What a statement does to the transaction it runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Read,
    Write,
    Begin,
    Commit,
    Rollback,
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
            text,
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
            text,
        }
    }

    /// The one opening a transaction.
    pub const fn begin() -> Self {
        Self::transaction(Kind::Begin, "BEGIN")
    }

    /// The one keeping what the transaction wrote.
    pub const fn commit() -> Self {
        Self::transaction(Kind::Commit, "COMMIT")
    }

    /// The one undoing what the transaction wrote.
    pub const fn rollback() -> Self {
        Self::transaction(Kind::Rollback, "ROLLBACK")
    }

    const fn transaction(kind: Kind, text: &'static str) -> Self {
        Self {
            kind,
            operation: text,
            collection: None,
            text,
        }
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
