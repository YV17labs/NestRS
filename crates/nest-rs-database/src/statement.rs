//! [`Statement`] — what a lease runs.

use std::borrow::Cow;
use std::fmt;

use crate::entity::EntityInfo;
use crate::sql::Sql;
use crate::value::Value;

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
    /// The entity its rows are read into, and what is bound to `$1` and on; `None` for a
    /// text sent as it stands, its rows counted.
    pub(crate) bound: Option<(&'static EntityInfo, Vec<Value>)>,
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
            text: Cow::Borrowed(text),
            bound: None,
        }
    }

    /// The one a select built.
    pub(crate) fn select(sql: Sql) -> Self {
        let (entity, collection, text, values) = sql.into_parts();
        Self {
            kind: Kind::Read,
            operation: "SELECT",
            collection: Some(collection),
            text: Cow::Owned(text),
            bound: Some((entity, values)),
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
            text: Cow::Borrowed(text),
            bound: None,
        }
    }

    /// Its text, `$1` and on standing where a value is bound, each with its type:
    /// `$1::bigint`.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The values bound, in the order of the text.
    pub fn values(&self) -> &[Value] {
        self.bound.as_ref().map_or(&[], |(_, values)| values)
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
