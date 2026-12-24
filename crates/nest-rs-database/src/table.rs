//! [`Table`] — the table an entity's rows stand in, and the texts that read and write them.

use std::fmt;
use std::sync::OnceLock;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::Node;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::sql::{ROW, Sql, quoted};
use crate::statement::{Kind, Statement};
use crate::value::{SqlType, Value};

/// An entity's table, which no statement names but the ones reading and writing its rows.
#[derive(Debug)]
pub struct Table {
    name: &'static str,
    texts: OnceLock<Texts>,
}

/// The texts every statement of a table is made of, written once.
#[derive(Debug)]
struct Texts {
    /// The columns, as they are read.
    columns: String,
    /// The rows read.
    from: String,
    insert: String,
    update: String,
    /// What keeps to the live rows.
    live: String,
}

impl Table {
    /// The table `name`, after its schema and a dot where it has one.
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            texts: OnceLock::new(),
        }
    }
}

/// Its name, as its entity gives it.
impl fmt::Display for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

fn texts(entity: &'static EntityInfo) -> &'static Texts {
    entity.table.texts.get_or_init(|| {
        let columns: Vec<String> = entity.columns.iter().map(selected).collect();
        let names = entity.columns.iter().map(|column| column.name);
        let names: Vec<String> = names.map(|name| format!("\"{name}\"")).collect();
        let table = quoted(entity.table.name);
        let live =
            |place: usize| format!(" WHERE {ROW}.\"{}\" IS NULL", entity.columns[place].name);
        Texts {
            columns: columns.join(", "),
            from: format!(" FROM {table} AS {ROW}"),
            insert: format!(
                "INSERT INTO {table} AS {ROW} ({}) VALUES (",
                names.join(", ")
            ),
            update: format!("UPDATE {table} AS {ROW} SET "),
            live: entity.deleted_at.map_or_else(String::new, live),
        }
    })
}

/// The statement reading the live rows of `entity` that meet each of `conditions`.
pub(crate) fn rows(entity: &'static EntityInfo, conditions: Vec<Node>) -> Sql {
    let texts = texts(entity);
    let mut sql = Sql::starting(entity, entity.table.name, "SELECT ");
    sql.reads(&texts.columns);
    sql.push(&texts.from);
    live(entity, conditions, &mut sql);
    sql
}

/// Keep to the live rows that meet each of `conditions`: every statement naming the table and
/// finding rows in it goes through here.
fn live(entity: &'static EntityInfo, conditions: Vec<Node>, sql: &mut Sql) {
    sql.push(&texts(entity).live);
    let mut joint = entity.deleted_at.map_or(" WHERE ", |_| " AND ");
    for condition in conditions {
        sql.push(joint);
        condition.write(sql);
        joint = " AND ";
    }
}

const NO_KEY: &str = "a row is met by the entity's key, a `unique` column or the columns of a \
                      `unique(...)` list, and this names none of them";

const NOT_GIVEN: &str = "a row is met by what the insert gives here, and it leaves it to the \
                         database: give it with `.set`";

/// The statement inserting `row` in `entity`'s table, a column it does not set being the
/// database's to give, and nothing where a live row holds what it gives `key`, if any is named.
pub(crate) fn insert(
    entity: &'static EntityInfo,
    mut row: Changeset,
    key: &[ColumnName],
) -> Statement {
    let texts = texts(entity);
    let mut sql = Sql::starting(entity, entity.table.name, &texts.insert);
    let mut joint = "";
    for (place, column) in entity.columns.iter().enumerate() {
        sql.push(joint);
        sql.writes(Some(place));
        match row.take(column.name).next() {
            Some(change) => change.to.write(&mut sql),
            None if key.contains(&column.name) => {
                sql.bind(Value::Refused(SqlType::Text, NOT_GIVEN));
            }
            None => sql.push("DEFAULT"),
        }
        joint = ", ";
    }
    sql.push(")");
    if !key.is_empty() {
        joint = " ON CONFLICT (";
        for column in key {
            sql.push(joint);
            sql.name(*column);
            joint = ", ";
        }
        if !entity.is_unique(key) {
            let named = |column: &ColumnInfo| key.contains(&column.name);
            sql.writes(entity.columns.iter().position(named));
            sql.bind(Value::Refused(SqlType::Text, NO_KEY));
        }
        sql.push(")");
        live(entity, Vec::new(), &mut sql);
        sql.push(" DO NOTHING");
    }
    answered(entity, "INSERT", sql)
}

/// The statement setting `changes` on the live rows of `entity` that meet each of
/// `conditions`, `given` being what the insert it stands for gives.
pub(crate) fn update(
    entity: &'static EntityInfo,
    mut changes: Changeset,
    given: Changeset,
    conditions: Vec<Node>,
) -> Statement {
    let mut sql = Sql::starting(entity, entity.table.name, &texts(entity).update);
    sql.given = given;
    let mut joint = "";
    for (place, column) in entity.columns.iter().enumerate() {
        let parents = changes.parents(column.name);
        for change in parents.chain(changes.take(column.name)) {
            sql.push(joint);
            sql.writes(Some(place));
            sql.name(column.name);
            for key in change.keys {
                sql.push("[");
                sql.bind(Value::Text(key.to_owned()));
                sql.push("]");
            }
            sql.push(" = ");
            change.to.write(&mut sql);
            joint = ", ";
        }
    }
    sql.writes(None);
    live(entity, conditions, &mut sql);
    answered(entity, "UPDATE", sql)
}

/// The write `sql` is, answering each row it wrote as the database keeps it.
fn answered(entity: &'static EntityInfo, operation: &'static str, mut sql: Sql) -> Statement {
    sql.push(" RETURNING ");
    sql.reads(&texts(entity).columns);
    Statement::of(Kind::Write, operation, sql)
}

/// What a statement reads `column` by. A native enum's is matched with its type as the
/// statement is parsed, which its cast alone would hide: Postgres drops the null.
fn selected(column: &ColumnInfo) -> String {
    let ColumnInfo { name, sql, .. } = column;
    match sql.cast() {
        "" => format!("{ROW}.\"{name}\""),
        cast => format!("COALESCE({ROW}.\"{name}\", NULL::{sql}){cast}"),
    }
}

/// The place of the column standing `at` bytes into the ones a statement reads: none past them.
pub(crate) fn column_at(entity: &EntityInfo, at: usize) -> Option<usize> {
    let mut end = 0;
    entity.columns.iter().position(|column| {
        end += selected(column).len() + ", ".len();
        at < end
    })
}
