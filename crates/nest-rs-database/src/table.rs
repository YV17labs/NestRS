//! [`Table`] — the table an entity's rows stand in, and the statements that read and write
//! them: nothing else writes its name, and none finds a row of it without a [`RowFilter`].

use std::fmt;
use std::sync::OnceLock;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::Node;
use crate::criteria::Criteria;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::erased_condition::ErasedCondition;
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
    /// The columns of its key.
    key: String,
    /// Whether a row is one of those locked under the name `nestrs_met`.
    met: String,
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
        let key = entity.key.iter().map(|place| entity.columns[*place].name);
        let (key, met): (Vec<String>, Vec<String>) = key
            .map(|name| {
                let key = format!("{ROW}.\"{name}\"");
                (key.clone(), format!("{key} = nestrs_met.\"{name}\""))
            })
            .unzip();
        Texts {
            columns: columns.join(", "),
            from: format!(" FROM {table} AS {ROW}"),
            insert: format!(
                "INSERT INTO {table} AS {ROW} ({}) VALUES (",
                names.join(", ")
            ),
            inserted: format!("old.\"{}\" IS NULL", entity.columns[entity.key[0]].name),
            update: format!("UPDATE {table} AS {ROW} SET "),
            key: key.join(", "),
            met: met.join(" AND "),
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

    /// The one answering whether `filter` reaches a row of `entity` that `asked` asks for.
    pub fn exists(entity: &'static EntityInfo, filter: RowFilter, asked: Criteria) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "SELECT EXISTS (SELECT 1");
        sql.answers(SqlType::Bool);
        sql.push(&texts(entity).from);
        held(entity, filter, asked.conditions, " WHERE ", &mut sql);
        sql.push(")");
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

impl Statement {
    /// The one inserting `row`, which `filter` says how its caller may leave: it answers the row,
    /// and whether it is kept.
    pub fn insert(entity: &'static EntityInfo, filter: RowFilter, row: Changeset) -> Self {
        answering(
            entity,
            filter.split().1,
            "INSERT",
            inserting(entity, row, &[]),
        )
    }

    /// The same, and nothing where a live row holds what it gives `key`.
    pub fn insert_unless_met(
        entity: &'static EntityInfo,
        filter: RowFilter,
        row: Changeset,
        key: &[ColumnName],
    ) -> Self {
        let mut sql = inserting(entity, row, key);
        sql.push(" DO NOTHING");
        answering(entity, filter.split().1, "INSERT", sql)
    }

    /// The same, a live row holding what it gives `key` becoming what `changes` says, which is
    /// something, where `met` reaches it. It answers whether the row was inserted, `old` being
    /// none then, before whether it is kept.
    pub fn insert_or_update(
        entity: &'static EntityInfo,
        filter: RowFilter,
        row: Changeset,
        key: &[ColumnName],
        met: RowFilter,
        changes: Changeset,
    ) -> Self {
        let texts = texts(entity);
        let mut sql = inserting(entity, row, key);
        sql.gives();
        sql.push(" DO UPDATE SET ");
        sets(entity, changes, &mut sql);
        // Of the live ones, though its index holds no other: one of every row may stand beside it.
        let (met, updated) = met.split();
        held(entity, met, Vec::new(), " WHERE ", &mut sql);
        sql.push(" RETURNING ");
        sql.reads(&texts.columns);
        sql.push(", ");
        sql.answers(SqlType::Bool);
        sql.push(&texts.inserted);
        let inserted = filter.split().1;
        if !(inserted.is_always() && updated.is_always()) {
            sql.answers(SqlType::Bool);
            sql.push(", CASE WHEN ");
            sql.push(&texts.inserted);
            sql.push(" THEN ");
            judged(inserted, &mut sql);
            sql.push(" ELSE ");
            judged(updated, &mut sql);
            sql.push(" END");
        }
        sql.ended(Kind::Write, "INSERT")
    }

    /// The one setting `changes` on the rows of `entity` that `filter` reaches and `asked` asks
    /// for: it answers each as it leaves it, and whether it is kept.
    pub fn update(
        entity: &'static EntityInfo,
        filter: RowFilter,
        asked: Criteria,
        changes: Changeset,
    ) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, &texts(entity).update);
        sets(entity, changes, &mut sql);
        let (filter, left) = filter.split();
        held(entity, filter, asked.conditions, " WHERE ", &mut sql);
        answering(entity, left, "UPDATE", sql)
    }

    /// The same, answering no row: how many it changed, and, where something is asked of what it
    /// leaves, how many of them are not kept. Rows put in an order, or counted off, are locked in
    /// it first.
    pub fn update_many(
        entity: &'static EntityInfo,
        filter: RowFilter,
        asked: Criteria,
        changes: Changeset,
    ) -> Self {
        let texts = texts(entity);
        let (filter, left) = filter.split();
        let mut sql = Sql::starting(entity, entity.table.name, "");
        let tallied = !left.is_always();
        // The lock an update of its own takes: a row pointing to one of them is not kept waiting.
        let found = found(
            entity,
            filter,
            asked,
            " FOR NO KEY UPDATE",
            tallied,
            &mut sql,
        );
        sql.push(&texts.update);
        sets(entity, changes, &mut sql);
        match found {
            None => {
                sql.push(" FROM nestrs_met WHERE ");
                sql.push(&texts.met);
            }
            Some((filter, conditions)) => held(entity, filter, conditions, " WHERE ", &mut sql),
        }
        if tallied {
            sql.push(" RETURNING ");
            judged(left, &mut sql);
            tally(&mut sql);
        }
        sql.ended(Kind::Write, "UPDATE")
    }
}

/// Start a write of many rows: with those it finds locked under the name `nestrs_met`, where they
/// are put in an order or counted off, and else with nothing, what finds them being handed back;
/// then with the name its `tallied` answer is read by.
fn found(
    entity: &'static EntityInfo,
    filter: RowFilter,
    mut asked: Criteria,
    lock: &'static str,
    tallied: bool,
    sql: &mut Sql,
) -> Option<(RowFilter, Vec<Node>)> {
    let conditions = std::mem::take(&mut asked.conditions);
    let mut joint = "WITH ";
    let mut apart = None;
    if asked.is_ordered() {
        let texts = texts(entity);
        sql.push("WITH nestrs_met AS MATERIALIZED (SELECT ");
        sql.push(&texts.key);
        sql.push(&texts.from);
        held(entity, filter, conditions, " WHERE ", sql);
        asked.write_order(entity, sql);
        sql.push(lock);
        sql.push(")");
        joint = ", ";
    } else {
        apart = Some((filter, conditions));
    }
    if tallied {
        sql.push(joint);
        sql.push("nestrs_left (kept) AS (");
    } else if apart.is_none() {
        sql.push(" ");
    }
    apart
}

/// Answer how many rows were written, and how many of them are not kept.
fn tally(sql: &mut Sql) {
    sql.push(") SELECT count(*), count(*) FILTER (WHERE NOT kept) FROM nestrs_left");
    sql.answers(SqlType::BigInt);
    sql.answers(SqlType::BigInt);
}

/// Write whether a row meets `left`, an unknown being a no.
fn judged(left: ErasedCondition, sql: &mut Sql) {
    sql.push("(");
    sql.reaching(live_alone, |sql| left.0.write(sql));
    sql.push(") IS TRUE");
}

/// The write `sql` is, answering each row it wrote as the database keeps it, then whether it
/// meets `left`, where that asks something of it.
fn answering(
    entity: &'static EntityInfo,
    left: ErasedCondition,
    operation: &'static str,
    mut sql: Sql,
) -> Statement {
    sql.push(" RETURNING ");
    sql.reads(&texts(entity).columns);
    if !left.is_always() {
        sql.answers(SqlType::Bool);
        sql.push(", ");
        judged(left, &mut sql);
    }
    sql.ended(Kind::Write, operation)
}

const NO_KEY: &str = "a row is met by the entity's key, a `unique` column or the columns of a \
                      `unique(...)` list, and this names none of them";

const NOT_GIVEN: &str = "a row is met by what the insert gives here, and it leaves it to the \
                         database: give it with `.set`";

const DELETED: &str = "a row is met among the live ones, and this one is inserted deleted: \
                       insert it alone";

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
