//! [`Table`] — the table an entity's rows stand in, and the statements that read and write
//! them: nothing else writes its name, and none finds a row of it without a [`RowFilter`].

use std::fmt;
use std::sync::OnceLock;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::Node;
use crate::criteria::Criteria;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::relation::Related;
use crate::row_filter::{RowFilter, live_alone};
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
    /// Its name, quoted, after its schema's.
    table: String,
    /// The columns, as they are read.
    columns: String,
    /// The table, as a statement of its own reads it.
    from: String,
    insert: String,
    /// Whether an upsert inserted the row it answers.
    inserted: String,
    update: String,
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
        Texts {
            columns: columns.join(", "),
            from: format!(" FROM {table} AS {ROW}"),
            insert: format!(
                "INSERT INTO {table} AS {ROW} ({}) VALUES (",
                names.join(", ")
            ),
            inserted: format!(", old.\"{}\" IS NULL", entity.columns[entity.key[0]].name),
            update: format!("UPDATE {table} AS {ROW} SET "),
            table,
        }
    })
}

impl Statement {
    /// The one reading the rows of `entity` that `filter` reaches and `criteria` asks for.
    pub fn rows(entity: &'static EntityInfo, filter: RowFilter, mut criteria: Criteria) -> Self {
        let texts = texts(entity);
        let mut sql = Sql::starting(entity, entity.table.name, "SELECT ");
        sql.reads(&texts.columns);
        sql.push(&texts.from);
        let conditions = std::mem::take(&mut criteria.conditions);
        held(entity, filter, conditions, " WHERE ", &mut sql);
        criteria.write_order(entity, &mut sql);
        sql.ended(Kind::Read, "SELECT")
    }
}

/// Keep to the rows `filter` reaches that meet each of `conditions`, `joint` standing before the
/// first of what is asked: every statement finding rows of a table goes through here.
fn held(
    entity: &'static EntityInfo,
    filter: RowFilter,
    conditions: Vec<Node>,
    mut joint: &'static str,
    sql: &mut Sql,
) {
    let mut asked = |sql: &mut Sql| sql.push(std::mem::replace(&mut joint, " AND "));
    if let Some((place, stamped)) = entity.deleted_at.zip(filter.deleted.asked()) {
        asked(sql);
        sql.column(entity.columns[place].name);
        sql.push(stamped);
    }
    if !filter.own.is_always() {
        asked(sql);
        sql.reaching(live_alone, |sql| filter.own.0.write(sql));
    }
    sql.reaching(filter.reaches, |sql| {
        for condition in conditions {
            asked(sql);
            condition.write(sql);
        }
    });
}

/// Whether the row `related` points to is there, is one its reader may read, and meets its
/// condition: false where it points to none.
pub(crate) fn related(related: Related, sql: &mut Sql) {
    let Related {
        key,
        target,
        condition,
    } = related;
    let (entity, points) = (target(), sql.row());
    let filter = RowFilter::scoped(sql.reaches()(entity), sql.reaches());
    sql.push("EXISTS (SELECT 1 FROM ");
    let row = sql.table(&texts(entity).table);
    sql.push(" WHERE ");
    sql.off(row, |sql| {
        sql.column(entity.columns[entity.key[0]].name);
        sql.push(" = ");
        sql.off(points, |sql| sql.column(key));
        held(entity, filter, vec![condition], " AND ", sql);
    });
    sql.push(")");
}

const NO_KEY: &str = "a row is met by the entity's key, a `unique` column or the columns of a \
                      `unique(...)` list, and this names none of them";

const NOT_GIVEN: &str = "a row is met by what the insert gives here, and it leaves it to the \
                         database: give it with `.set`";

const DELETED: &str = "a row is met among the live ones, and this one is inserted deleted: \
                       insert it alone";

/// The statement inserting `row` in `entity`'s table.
pub(crate) fn insert(entity: &'static EntityInfo, row: Changeset) -> Statement {
    answered(entity, "INSERT", inserting(entity, row, &[]))
}

/// The same, and nothing where a live row holds what it gives `key`.
pub(crate) fn insert_unless_met(
    entity: &'static EntityInfo,
    row: Changeset,
    key: &[ColumnName],
) -> Statement {
    let mut sql = inserting(entity, row, key);
    sql.push(" DO NOTHING");
    answered(entity, "INSERT", sql)
}

/// The same, a live row holding what it gives `key` becoming what `changes` says, which is
/// something. It answers whether the row was inserted beside it, `old` being then none, and
/// nothing where the row met is a deleted one.
pub(crate) fn insert_or_update(
    entity: &'static EntityInfo,
    row: Changeset,
    key: &[ColumnName],
    changes: Changeset,
) -> Statement {
    let mut sql = inserting(entity, row, key);
    sql.gives();
    sql.push(" DO UPDATE SET ");
    sets(entity, changes, &mut sql);
    // Of the live ones, though its index holds no other: one of every row may stand beside it.
    held(
        entity,
        RowFilter::unscoped(),
        Vec::new(),
        " WHERE ",
        &mut sql,
    );
    sql.push(" RETURNING ");
    let texts = texts(entity);
    sql.reads(&texts.columns);
    sql.answers(SqlType::Bool);
    sql.push(&texts.inserted);
    sql.ended(Kind::Write, "INSERT")
}

/// The insert of `row`, a column it does not set being the database's to give, up to what it
/// does where a live row holds what it gives `key`, if any is named.
fn inserting(entity: &'static EntityInfo, mut row: Changeset, key: &[ColumnName]) -> Sql {
    let texts = texts(entity);
    let mut sql = Sql::starting(entity, entity.table.name, &texts.insert);
    let mut joint = "";
    for (place, column) in entity.columns.iter().enumerate() {
        sql.push(joint);
        sql.writes(Some(place));
        let deleted = !key.is_empty() && entity.deleted_at == Some(place);
        match row.take(column.name).next() {
            Some(change) if deleted && !change.is_null() => {
                sql.bind(Value::Refused(SqlType::Text, DELETED));
            }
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
        // What the index of the live rows says of itself, by which the server finds it.
        held(
            entity,
            RowFilter::unscoped(),
            Vec::new(),
            " WHERE ",
            &mut sql,
        );
    }
    sql
}

/// The statement setting `changes` on the rows of `entity` that `filter` reaches and that meet
/// each of `conditions`.
pub(crate) fn update(
    entity: &'static EntityInfo,
    filter: RowFilter,
    changes: Changeset,
    conditions: Vec<Node>,
) -> Statement {
    let mut sql = Sql::starting(entity, entity.table.name, &texts(entity).update);
    sets(entity, changes, &mut sql);
    held(entity, filter, conditions, " WHERE ", &mut sql);
    answered(entity, "UPDATE", sql)
}

/// Write what each column `changes` names becomes.
fn sets(entity: &EntityInfo, mut changes: Changeset, sql: &mut Sql) {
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
            change.to.write(sql);
            joint = ", ";
        }
    }
    sql.writes(None);
}

/// The write `sql` is, answering each row it wrote as the database keeps it.
fn answered(entity: &'static EntityInfo, operation: &'static str, mut sql: Sql) -> Statement {
    sql.push(" RETURNING ");
    sql.reads(&texts(entity).columns);
    sql.ended(Kind::Write, operation)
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
