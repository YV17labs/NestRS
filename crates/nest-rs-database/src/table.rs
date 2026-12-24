//! [`Table`] — the table an entity's rows stand in, and the one text that reads them.

use std::fmt;
use std::sync::OnceLock;

use crate::condition::Node;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::sql::{ROW, Sql, quoted};

/// An entity's table, which no statement names but the one reading its rows.
#[derive(Debug)]
pub struct Table {
    name: &'static str,
    /// The columns, the table and its live rows, written once.
    head: OnceLock<String>,
}

impl Table {
    /// The table `name`, after its schema and a dot where it has one.
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            head: OnceLock::new(),
        }
    }
}

/// Its name, as its entity gives it.
impl fmt::Display for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// The statement reading the live rows of `entity` that meet each of `conditions`.
pub(crate) fn rows(entity: &'static EntityInfo, conditions: Vec<Node>) -> Sql {
    let table = &entity.table;
    let mut sql = Sql::starting(entity, table.name, table.head.get_or_init(|| head(entity)));
    let mut joint = entity.deleted_at.map_or(" WHERE ", |_| " AND ");
    for condition in conditions {
        sql.push(joint);
        condition.write(&mut sql);
        joint = " AND ";
    }
    sql
}

/// The table and the condition of its live rows are written together, so that nothing
/// can name the first and leave out the second.
fn head(entity: &EntityInfo) -> String {
    let columns: Vec<String> = entity.columns.iter().map(selected).collect();
    let table = quoted(entity.table.name);
    let live = entity.deleted_at.map_or_else(String::new, |place| {
        format!(" WHERE {} IS NULL", columns[place])
    });
    format!("SELECT {} FROM {table} AS {ROW}{live}", columns.join(", "))
}

/// What a select reads `column` by. A native enum's is matched with its type as the
/// statement is parsed, which its cast alone would hide: Postgres drops the null.
fn selected(column: &ColumnInfo) -> String {
    let ColumnInfo { name, sql, .. } = column;
    match sql.cast() {
        "" => format!("{ROW}.\"{name}\""),
        cast => format!("COALESCE({ROW}.\"{name}\", NULL::{sql}){cast}"),
    }
}

/// The place of the column a refusal of the select reading `entity` points at, `at`
/// characters into its text, the first being 1: none past the columns.
pub(crate) fn column_at(entity: &EntityInfo, at: usize) -> Option<usize> {
    let mut end = "SELECT ".len();
    entity.columns.iter().position(|column| {
        end += selected(column).chars().count() + ", ".len();
        at <= end
    })
}
