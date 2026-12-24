//! [`Sql`] — a statement being written.

use crate::entity::EntityInfo;
use crate::value::Value;

/// What a select calls the row it reads: never its table's own name, which another
/// column may bear.
pub(crate) const ROW: &str = "t1";

/// A text made of texts of the source and of `$n::type`, each value bound beside it:
/// nothing here takes a text a caller built.
pub(crate) struct Sql {
    entity: &'static EntityInfo,
    collection: &'static str,
    text: String,
    values: Vec<Value>,
}

impl Sql {
    /// The statement on `collection`, the table of `entity`, that `head` starts, which
    /// `table.rs` alone writes.
    pub(crate) fn starting(
        entity: &'static EntityInfo,
        collection: &'static str,
        head: &'static str,
    ) -> Self {
        Self {
            entity,
            collection,
            text: head.to_owned(),
            values: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self, text: &'static str) {
        self.text.push_str(text);
    }

    /// Write the column `name` of the row read.
    pub(crate) fn column(&mut self, name: &'static str) {
        self.text.push_str(&format!("{ROW}.\"{name}\""));
    }

    /// Bind `value`, and write the place it stands at, its type beside it: sqlx keeps a
    /// prepared statement by its text alone (`.claude/upstream/sqlx.md`).
    pub(crate) fn bind(&mut self, value: Value) {
        let list = if matches!(value, Value::List(..)) {
            "[]"
        } else {
            ""
        };
        let word = value.sql().word();
        self.values.push(value);
        self.text
            .push_str(&format!("${}::{word}{list}", self.values.len()));
    }

    /// The entity, its table, the text and the values bound to it.
    pub(crate) fn into_parts(self) -> (&'static EntityInfo, &'static str, String, Vec<Value>) {
        (self.entity, self.collection, self.text, self.values)
    }
}
