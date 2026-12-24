//! [`Sql`] — a statement being written.

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::entity::EntityInfo;
use crate::statement::{Binding, Mark};
use crate::value::Value;

/// What a statement calls the row it reads or writes: never its table's own name, which
/// another column may bear.
pub(crate) const ROW: &str = "t1";

/// `name` as a statement writes it, after its schema where it has one.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('.', "\".\""))
}

/// A text made of texts of the source and of `$n::type`, each value bound beside it:
/// nothing here takes a text a caller built.
pub(crate) struct Sql {
    pub(crate) collection: &'static str,
    pub(crate) text: String,
    pub(crate) bound: Binding,
    /// What the insert an update stands for gives.
    pub(crate) given: Changeset,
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
            collection,
            text: head.to_owned(),
            bound: Binding {
                entity,
                values: Vec::new(),
                written: Vec::new(),
                read: 0,
            },
            given: Changeset::default(),
        }
    }

    pub(crate) fn push(&mut self, text: &'static str) {
        self.text.push_str(text);
    }

    /// Write `columns`, the ones each row it answers holds.
    pub(crate) fn reads(&mut self, columns: &'static str) {
        self.bound.read = self.text.len();
        self.push(columns);
    }

    /// Say that what follows is written into the column at `place`, or into none.
    pub(crate) fn writes(&mut self, place: Option<usize>) {
        self.bound.written.push(Mark {
            place,
            text: self.text.len(),
            values: self.bound.values.len(),
        });
    }

    /// Write the column `name` of the row read or written.
    pub(crate) fn column(&mut self, name: ColumnName) {
        self.text.push_str(&format!("{ROW}.\"{name}\""));
    }

    /// Write `name` alone, as the column a write sets is said.
    pub(crate) fn name(&mut self, name: ColumnName) {
        self.text.push_str(&format!("\"{name}\""));
    }

    /// Bind `value`, and write the place it stands at, its type beside it: sqlx keeps a
    /// prepared statement by its text alone (`.claude/upstream/sqlx.md`). One no column is to
    /// be given becomes its refusal here, which no statement holding it is sent past.
    pub(crate) fn bind(&mut self, value: Value) {
        let sql = value.sql();
        let refused = value.unwritable().map(|why| Value::Refused(sql, why));
        self.bound.values.push(refused.unwrap_or(value));
        let place = self.bound.values.len();
        self.text
            .push_str(&format!("${place}{}::{sql}", sql.cast()));
    }
}
