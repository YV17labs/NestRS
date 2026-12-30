//! [`Table`] — the table an entity's rows stand in, and the statements that read and write
//! them: nothing else writes its name, and none finds a row of it without a [`RowFilter`].

use std::fmt;
use std::mem;
use std::ops::Range;
use std::sync::OnceLock;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::Node;
use crate::criteria::{Criteria, Member};
use crate::entity::{ColumnInfo, EntityInfo};
use crate::erased_condition::ErasedCondition;
use crate::expression::Expr;
use crate::inventory::{self, Over, Pointed, Pointer};
use crate::reference::Reference;
use crate::relation::{Origin, Related};
use crate::relation_info::RelationInfo;
use crate::row_filter::RowFilter;
use crate::sql::{ROW, Row, Selected, Sql, operator, quoted};
use crate::statement::{Kind, Statement};
use crate::timestamp::Timestamp;
use crate::value::{SqlType, Value};

/// An entity's table, which no statement names but the ones reading and writing its rows.
pub struct Table {
    name: &'static str,
    texts: OnceLock<Texts>,
    keys: OnceLock<Vec<(usize, Pointer)>>,
}

/// The texts every statement of a table is made of, written once.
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
    delete: String,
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
            keys: OnceLock::new(),
        }
    }
}

/// Two entities may read the rows of one.
impl PartialEq for Table {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

/// Its name alone: two entities may point to each other.
impl fmt::Debug for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Table({})", self.name)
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
        let columns = entity.columns.iter();
        let columns = columns.map(|column| Selected(Row::Of(1), column).to_string());
        let columns: Vec<String> = columns.collect();
        let table = quoted(entity.table.name);
        let key = entity.key.iter().map(|place| entity.columns[*place].name);
        let (key, met): (Vec<String>, Vec<String>) = key
            .map(|name| {
                let key = format!("{ROW}.\"{name}\"");
                let same = operator!("=");
                (key.clone(), format!("{key}{same}nestrs_met.\"{name}\""))
            })
            .unzip();
        Texts {
            columns: columns.join(", "),
            from: format!(" FROM {table} AS {ROW}"),
            insert: format!("INSERT INTO {table} AS {ROW}"),
            inserted: format!("old.\"{}\" IS NULL", entity.columns[entity.key[0]].name),
            update: format!("UPDATE {table} AS {ROW} SET "),
            delete: format!("DELETE FROM {table} AS {ROW}"),
            key: key.join(", "),
            met: met.join(" AND "),
            table,
        }
    })
}

/// The columns of `entity` through which one of its rows may point to another, by their places.
pub(crate) fn keys(entity: &'static EntityInfo) -> &'static [(usize, Pointer)] {
    let keys = &entity.table.keys;
    keys.get_or_init(|| inventory::keys(entity))
}

impl Statement {
    /// The one reading the rows of `entity` that `filter` reaches and `asked` asks for, and what it
    /// adds to each.
    pub fn rows(entity: &'static EntityInfo, filter: RowFilter, mut asked: Criteria) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "SELECT ");
        let joins = selecting(entity, &filter, &mut asked, &mut sql);
        sql.push(&texts(entity).from);
        finding(entity, &filter, (joins, None), asked, &mut sql);
        sql.ended(Kind::Read, "SELECT")
    }

    /// The one reading the rows that `related` reaches from each of `keys` and `filter` does, and
    /// what it adds to each, then the place where a row says which of the keys it is reached from: by
    /// what it holds, and, where it was chosen for one, after all it holds.
    pub(crate) fn rows_by_keys(
        related: Related,
        filter: RowFilter,
        keys: Vec<Value>,
    ) -> (Self, usize) {
        let Related {
            far,
            target,
            mut asked,
            ..
        } = related;
        let entity = target();
        let place = entity.place(far);
        let column = &entity.columns[place];
        if !asked.is_of_each_key() {
            asked.one_of(column, keys);
            return (Self::rows(entity, filter, asked), place);
        }
        // A bound is each key's own, and so is a window: their rows are looked for key by key.
        let mut sql = Sql::starting(
            entity,
            entity.table.name,
            "SELECT nestrs_rows.*, nestrs_from.key FROM ",
        );
        unnested([Value::List(&column.sql, keys)], &mut sql);
        sql.push(" AS nestrs_from (key) CROSS JOIN LATERAL (SELECT ");
        let joins = selecting(entity, &filter, &mut asked, &mut sql);
        sql.push(&texts(entity).from);
        finding(entity, &filter, (joins, Some(far)), asked, &mut sql);
        sql.push(") AS nestrs_rows");
        let from = sql.width();
        sql.answers(column.sql);
        (sql.ended(Kind::Read, "SELECT"), from)
    }

    /// The one answering whether `filter` reaches a row of `entity` that `asked` asks for.
    pub fn exists(entity: &'static EntityInfo, filter: RowFilter, mut asked: Criteria) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "SELECT EXISTS (SELECT 1");
        sql.answers(SqlType::Bool);
        sql.push(&texts(entity).from);
        asked.any();
        finding(entity, &filter, (Vec::new(), None), asked, &mut sql);
        sql.push(")");
        sql.ended(Kind::Read, "SELECT")
    }

    /// The one answering what `groups` asks of the rows of `entity` that `filter` reaches and `asked`
    /// asks for: group by group where it says keys, or else all together.
    pub fn groups(
        entity: &'static EntityInfo,
        filter: RowFilter,
        mut asked: Criteria,
        mut groups: Criteria,
    ) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "SELECT ");
        let keys: Vec<_> = groups.keys().cloned().collect();
        // A server asks a `HAVING` of no aggregate among the conditions, and may add up below a join:
        // of a row out of reach too.
        let fenced = !keys.is_empty() && groups.can_fail() && !filter.own.is_always();
        selecting(entity, &filter, &mut groups, &mut sql);
        let conditions = mem::take(&mut asked.conditions);
        let meeting = |sql: &mut Sql| held(entity, &filter, conditions, " WHERE ", sql);
        let bounded = asked.counts_off();
        if bounded || fenced {
            let fence = if bounded {
                ""
            } else {
                asked.bare();
                " OFFSET 0"
            };
            let own = sql.row();
            sql.push(" FROM ");
            whole((entity, &filter), meeting, asked, &mut sql);
            sql.push(fence);
            sql.called(")", own);
        } else {
            sql.push(&texts(entity).from);
            meeting(&mut sql);
        }
        grouped(&keys, groups, &mut sql);
        sql.ended(Kind::Read, "SELECT")
    }

    /// The one answering whether there are rows of `entity` that `asked` asks for and `filter`
    /// reaches none of them. Deleted ones count, which the index of a key may hold too.
    pub fn hidden(entity: &'static EntityInfo, filter: RowFilter, asked: Criteria) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "SELECT EXISTS (SELECT 1");
        sql.answers(SqlType::Bool);
        sql.push(&texts(entity).from);
        let every = RowFilter::unscoped().with_deleted();
        held(
            entity,
            &every,
            asked.conditions.clone(),
            " WHERE ",
            &mut sql,
        );
        sql.push(") AND NOT EXISTS (SELECT 1");
        sql.push(&texts(entity).from);
        held(entity, &filter, asked.conditions, " WHERE ", &mut sql);
        sql.push(")");
        sql.ended(Kind::Read, "SELECT")
    }

    /// The one answering whether a live row of `entity`, its key one of `keys`, points by the
    /// relation of `over` to a deleted one. Where none does, those they point to stay live until the
    /// transaction ends.
    pub fn dangling(entity: &'static EntityInfo, keys: &[Vec<Value>], over: Over) -> Self {
        let ((from, relation), deleted) = over;
        let (target, head) = (
            (relation.target)(),
            "WITH nestrs_over AS MATERIALIZED (SELECT ",
        );
        let mut sql = Sql::starting(entity, entity.table.name, head);
        sql.name(deleted);
        sql.push(" FROM ");
        let row = sql.table(&texts(target).table);
        sql.push(" WHERE ");
        sql.off(row, |sql| sql.column(relation.found_by().name));
        sql.push(concat!(operator!("="), "ANY (SELECT "));
        sql.column(from.columns[relation.key].name);
        sql.push(&texts(entity).from);
        live_among(entity, keys, " WHERE ", &mut sql);
        // What a soft delete takes of a row that others point to conflicts with it.
        sql.push(") FOR KEY SHARE) SELECT EXISTS (SELECT 1 FROM nestrs_over WHERE ");
        sql.name(deleted);
        sql.push(" IS NOT NULL)");
        sql.answers(SqlType::Bool);
        sql.ended(Kind::Read, "SELECT")
    }
}

/// That a row holds the key it is reached from.
const OF_KEY: &str = concat!(operator!("="), "nestrs_from.key");

/// Write what is answered of a row of `entity`: its columns, unless `asked` chooses values in their
/// place, then each member it asks for. It answers the rows of other entities read beside it, each
/// before those read beside it.
fn selecting(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    asked: &mut Criteria,
    sql: &mut Sql,
) -> Vec<Join> {
    let from = (!asked.chosen).then_some(0);
    if from.is_some() {
        sql.reads(entity);
        sql.push(&texts(entity).columns);
    }
    let (mut joins, members) = (Vec::new(), mem::take(&mut asked.members));
    sql.reaching(filter.reaches, |sql| {
        beside((entity, from), members, &mut joins, sql);
    });
    joins
}

/// Write `members` of the row read here, one of `entity` whose values start at `from` where all are
/// answered. Name in `joins` those they join to it, and say what they read apart for it: a list, or
/// the first of one, would answer a row once for each it reaches.
fn beside(
    (entity, from): (&'static EntityInfo, Option<usize>),
    members: Vec<Member>,
    joins: &mut Vec<Join>,
    sql: &mut Sql,
) {
    for member in members {
        let mut related = match member {
            Member::Value(by, kind) => {
                sql.chosen(entity, by, kind);
                continue;
            }
            Member::Related(related) => *related,
        };
        let asked = &mut related.asked;
        if related.many || asked.is_ordered() || asked.is_of_each_key() {
            let near = entity.place(related.near);
            match from {
                Some(from) => sql.reads_apart(from + near, false, related),
                None => {
                    // Its key may not be one of the values chosen.
                    let hidden = sql.width();
                    sql.reads_column(entity, near);
                    sql.reads_apart(hidden, true, related);
                }
            }
            continue;
        }
        let (target, within) = ((related.target)(), mem::take(&mut asked.members));
        let (near, row) = (sql.row(), sql.another());
        joins.push(Join {
            related,
            near,
            beneath: (from.unwrap_or(0) > 0).then(|| entity.columns[entity.key[0]].name),
            row,
        });
        sql.joined(|sql| {
            let from = Some(sql.width());
            sql.off(row, |sql| {
                (0..target.columns.len()).for_each(|place| sql.reads_column(target, place));
                beside((target, from), within, joins, sql);
            });
        });
    }
}

/// Write the `keys` of `groups`, which of the groups are asked for and in what order.
fn grouped(keys: &[Expr], mut groups: Criteria, sql: &mut Sql) {
    // Written twice, what a key is computed of would be two values to the server: its place stands
    // for it.
    let write = |by: Expr, sql: &mut Sql| match keys.iter().position(|key| *key == by) {
        Some(place) if by.plain().is_none() => sql.nth(place + 1),
        _ => by.write(sql),
    };
    let mut joint = " GROUP BY ";
    for key in keys {
        sql.push(joint);
        write(key.clone(), sql);
        joint = ", ";
    }
    let mut joint = " HAVING ";
    for condition in mem::take(&mut groups.conditions) {
        sql.push(joint);
        condition.write(sql);
        joint = " AND ";
    }
    groups.write_order(keys.iter().cloned(), sql, write);
}

/// Bring in `joins`, keep to the rows that `filter` reaches and `asked` asks for, and that hold in
/// `far`, where one is said, the key they are looked for by, and put them in their order.
fn finding(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    (joins, far): (Vec<Join>, Option<ColumnName>),
    mut asked: Criteria,
    sql: &mut Sql,
) {
    sql.reaching(filter.reaches, |sql| {
        for join in joins {
            join.write(sql);
        }
    });
    let mut joint = " WHERE ";
    if let Some(far) = far {
        sql.push(joint);
        sql.column(far);
        sql.push(OF_KEY);
        joint = " AND ";
    }
    let conditions = mem::take(&mut asked.conditions);
    held(entity, filter, conditions, joint, sql);
    ordered(entity, filter, asked, sql);
}

/// A row of another entity read beside the one it is related to.
struct Join {
    related: Related,
    /// What the row it is related to is called.
    near: Row,
    /// The key of that row, where it is a joined one, which may be absent.
    beneath: Option<ColumnName>,
    /// What it is called.
    row: Row,
}

const SEVERAL: &str =
    "a relation to one row goes by a column that several may hold: mark it unique";

impl Join {
    /// Bring in the row it is related to, where there is one its reader may read: asked of anywhere
    /// but here, what holds it to them would take the row it is added to away.
    fn write(self, sql: &mut Sql) {
        let Related {
            near: held,
            far,
            target,
            asked,
            ..
        } = self.related;
        let entity = target();
        sql.push(" LEFT JOIN ");
        sql.called(&texts(entity).table, self.row);
        sql.push(" ON ");
        if !entity.is_unique(&[far]) {
            sql.bind(Value::Refused(SqlType::Bool, SEVERAL));
            sql.push(" AND ");
        }
        // The key it holds is none where it is absent, and Postgres may take it for the one the
        // filter of that row asks for: `.claude/upstream/postgresql.md`.
        if let Some(key) = self.beneath {
            sql.off(self.near, |sql| sql.column(key));
            sql.push(" IS NOT NULL AND ");
        }
        let holds = |sql: &mut Sql| sql.off(self.near, |sql| sql.column(held));
        let filter = reachable(entity, sql);
        sql.off(self.row, |sql| {
            holding(entity, &filter, (far, holds), asked.conditions, sql);
        });
    }
}

/// The rows of `entity` that a relation written here reaches.
fn reachable(entity: &'static EntityInfo, sql: &Sql) -> RowFilter {
    RowFilter::scoped(sql.reaches()(entity), sql.reaches())
}

/// Keep to the live rows of `entity` whose key is one of `keys`, a value for each of its columns.
fn live_among(
    entity: &'static EntityInfo,
    keys: &[Vec<Value>],
    joint: &'static str,
    sql: &mut Sql,
) {
    held(entity, &RowFilter::unscoped(), Vec::new(), joint, sql);
    let mut lists = Vec::new();
    for (part, place) in entity.key.iter().enumerate() {
        let column = &entity.columns[*place];
        let list = keys.iter().filter_map(|key| key.get(part).cloned());
        lists.push(Value::List(&column.sql, list.collect()));
        sql.push(" AND ");
        sql.column(column.name);
        sql.push(concat!(operator!("="), "ANY("));
        sql.bind(lists[part].clone());
        sql.push(")");
    }
    if lists.len() > 1 {
        sql.push(" AND ((");
        sql.push(&texts(entity).key);
        sql.push(concat!(")", operator!("="), "ANY (SELECT * FROM "));
        unnested(lists, sql);
        // The server then hashes them once, and never joins them, which may read them for each row.
        sql.push(")) IS TRUE");
    }
}

/// Write the rows that `lists` hold side by side, a column for each. `unnest` takes any array, so
/// one another role left on the app's search path would be nearer than the server's own
/// (CVE-2018-1058).
fn unnested(lists: impl IntoIterator<Item = Value>, sql: &mut Sql) {
    let mut joint = "ROWS FROM (pg_catalog.unnest(";
    for list in lists {
        sql.push(joint);
        sql.bind(list);
        joint = "), pg_catalog.unnest(";
    }
    sql.push("))");
}

/// Keep to the rows `filter` reaches that meet each of `conditions`, `joint` standing before the
/// first of what is asked: every statement finding rows of a table goes through here.
fn held(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    conditions: Vec<Node>,
    mut joint: &'static str,
    sql: &mut Sql,
) {
    if reached(entity, filter, joint, sql) {
        joint = " AND ";
    }
    // What stands beside what can fail stays in sight of the indexes.
    let apart = |node: Node| match node.can_fail() {
        true => node.operands(),
        false => vec![node],
    };
    let conditions = conditions.into_iter().flat_map(apart);
    let (fallible, sure): (Vec<_>, Vec<_>) = conditions.partition(Node::can_fail);
    sql.reaching(filter.reaches, |sql| {
        for condition in sure {
            sql.push(joint);
            condition.write(sql);
            joint = " AND ";
        }
        if !fallible.is_empty() {
            sql.push(joint);
            shielded(entity, filter, sql, |sql| Node::All(fallible).write(sql));
        }
    });
}

/// Keep to the rows `filter` reaches, `joint` standing before what it asks, and answer whether it
/// asks something.
fn reached(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    mut joint: &'static str,
    sql: &mut Sql,
) -> bool {
    let stamped = entity.deleted_at.zip(filter.deleted.asked());
    if let Some((place, stamped)) = stamped {
        sql.push(joint);
        sql.column(entity.columns[place].name);
        sql.push(stamped);
        joint = " AND ";
    }
    let own = !filter.own.is_always();
    if own {
        sql.push(joint);
        sql.ruled(|sql| filter.own.0.clone().write(sql));
    }
    own || stamped.is_some()
}

/// What `write` writes, which a row can fail, computed of those `filter` reaches alone: the server
/// asks what it likes first, and an error of a row its caller may not read would tell of it.
fn shielded(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    sql: &mut Sql,
    write: impl FnOnce(&mut Sql),
) {
    if filter.own.is_always() {
        return write(sql);
    }
    reached(entity, filter, "CASE WHEN ", sql);
    sql.push(" THEN ");
    write(sql);
    sql.push(" END");
}

/// Write the order of `asked` and how many of the rows `filter` reaches it wants.
fn ordered(entity: &'static EntityInfo, filter: &RowFilter, asked: Criteria, sql: &mut Sql) {
    let key = entity.key.iter();
    let key = key.map(|place| Expr::Column(entity.columns[*place].name));
    asked.write_order(key, sql, |by, sql| {
        if by.can_fail() {
            shielded(entity, filter, sql, |sql| by.write(sql));
        } else {
            by.write(sql);
        }
    });
}

const LIFTED: &str = "a rule that bars by a relation with an order or a bound would be lifted by \
                      deleting the row it chooses: say it of every row";

/// Whether a row `related` reaches is there, one its reader may read, and meets what is asked: false
/// where it reaches none. It is a live one, but where a rule bars what it finds: a soft delete of
/// that row would else lift the bar.
pub(crate) fn related(related: Related, sql: &mut Sql) {
    let Related {
        near,
        far,
        target,
        mut asked,
        test,
        ..
    } = related;
    let (entity, points) = (target(), sql.row());
    let filter = reachable(entity, sql);
    let filter = match sql.bars() {
        true if asked.counts_off() => {
            return sql.bind(Value::Refused(SqlType::Bool, LIFTED));
        }
        true => filter.with_deleted(),
        false => filter,
    };
    let holds = |sql: &mut Sql| sql.off(points, |sql| sql.column(near));
    let conditions = mem::take(&mut asked.conditions);
    if !asked.counts_off() {
        return stands(entity, &filter, (far, holds), conditions, "", sql);
    }
    sql.push("EXISTS (SELECT 1 FROM ");
    let chosen = chosen(entity, &filter, (far, holds), conditions, asked, sql);
    if let Some(test) = test {
        sql.push(" WHERE ");
        sql.off(chosen, |sql| test.write(sql));
    }
    sql.push(")");
}

/// Whether the row read here is one of those `origin` reaches: from one row alone, live and one
/// their reader may read, as the rows it reaches are.
pub(crate) fn reached_from(origin: Origin, sql: &mut Sql) {
    let Origin {
        entity,
        keyed,
        related,
    } = origin;
    let Related {
        near,
        far,
        target,
        mut asked,
        ..
    } = related;
    let (entity, target, row) = (entity(), target(), sql.row());
    let (filter, keyed) = (reachable(entity, sql), vec![keyed]);
    if !asked.counts_off() {
        let holds = |sql: &mut Sql| sql.off(row, |sql| sql.column(far));
        return stands(entity, &filter, (near, holds), keyed, "", sql);
    }
    // An `EXISTS` of its own would choose them again for each row read.
    sql.push("EXISTS (SELECT 1 FROM ");
    let from = sql.table(&texts(entity).table);
    sql.push(" CROSS JOIN LATERAL ");
    let conditions = mem::take(&mut asked.conditions);
    let holds = |sql: &mut Sql| sql.off(from, |sql| sql.column(near));
    let filtered = reachable(target, sql);
    let chosen = chosen(target, &filtered, (far, holds), conditions, asked, sql);
    let mut joint = " WHERE ";
    for place in target.key {
        let key = target.columns[*place].name;
        sql.push(joint);
        sql.off(chosen, |sql| sql.column(key));
        sql.push(operator!("="));
        sql.column(key);
        joint = " AND ";
    }
    sql.off(from, |sql| held(entity, &filter, keyed, joint, sql));
    sql.push(")");
}

/// Write the rows of `entity` that `filter` reaches, that hold in a column what is written beside
/// it and meet `conditions`, those of them `asked` chooses, and answer what they are called.
fn chosen(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    by: (ColumnName, impl FnOnce(&mut Sql)),
    conditions: Vec<Node>,
    asked: Criteria,
    sql: &mut Sql,
) -> Row {
    let meeting = |sql: &mut Sql| {
        sql.push(" WHERE ");
        holding(entity, filter, by, conditions, sql);
    };
    whole((entity, filter), meeting, asked, sql);
    let chosen = sql.another();
    sql.called(")", chosen);
    chosen
}

/// Write, from its `(` on, a select of the rows of `entity` that `meeting` keeps to, held to
/// `filter`, those of them `asked` chooses.
fn whole(
    (entity, filter): (&'static EntityInfo, &RowFilter),
    meeting: impl FnOnce(&mut Sql),
    asked: Criteria,
    sql: &mut Sql,
) {
    let (mut joint, row) = ("(SELECT ", sql.another());
    sql.off(row, |sql| {
        for column in entity.columns {
            sql.push(joint);
            sql.column(column.name);
            joint = ", ";
        }
        sql.push(" FROM ");
        sql.called(&texts(entity).table, row);
        meeting(sql);
        ordered(entity, filter, asked, sql);
    });
}

/// Write whether a row of `entity` that `filter` reaches holds in a column what is written beside
/// it, and meets `conditions`, a `lock` taken of it where one is said.
fn stands(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    by: (ColumnName, impl FnOnce(&mut Sql)),
    conditions: Vec<Node>,
    lock: &'static str,
    sql: &mut Sql,
) {
    sql.push("EXISTS (SELECT 1 FROM ");
    let row = sql.table(&texts(entity).table);
    sql.push(" WHERE ");
    sql.off(row, |sql| holding(entity, filter, by, conditions, sql));
    sql.push(lock);
    sql.push(")");
}

/// Keep to the rows `filter` reaches that hold in a column what is written beside it, and that meet
/// each of `conditions`.
fn holding(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    (column, holds): (ColumnName, impl FnOnce(&mut Sql)),
    conditions: Vec<Node>,
    sql: &mut Sql,
) {
    sql.column(column);
    sql.push(operator!("="));
    holds(sql);
    held(entity, filter, conditions, " AND ", sql);
}

/// Write whether a row that `filter` reaches is the one `reference` points to, a `lock` taken of it.
fn found_by(reference: &Reference, filter: &RowFilter, lock: &'static str, sql: &mut Sql) {
    let found = (reference.by.1.found_by().name, |sql: &mut Sql| {
        reference.value(sql)
    });
    stands(reference.target(), filter, found, Vec::new(), lock, sql);
}

/// Keep a write to where each of `references` points to a row it may, `joint` standing before the
/// first, and answer what stands before anything else it asks.
fn asking(references: &[Reference], mut joint: &'static str, sql: &mut Sql) -> &'static str {
    for reference in references {
        // What a soft delete takes of a row conflicts with it, and what an update of it takes does
        // not.
        let lock = reference.target().deleted_at.map(|_| " FOR KEY SHARE");
        sql.push(joint);
        if reference.unchanged {
            sql.push("(");
            sql.column(reference.column());
            sql.push(operator!("="));
            reference.value(sql);
            sql.push(" OR ");
        }
        found_by(reference, &reference.reaches(), lock.unwrap_or(""), sql);
        if reference.unchanged {
            sql.push(")");
        }
        joint = " AND ";
    }
    joint
}

impl Statement {
    /// The one answering whether there is a row an update of `entity` looked for, `sought` being
    /// the ones it reaches and what it asks of them; then, of each of `references`, the keys it
    /// gives, whether it may, and whether it points to a live row.
    pub fn referenced(
        entity: &'static EntityInfo,
        sought: Option<(RowFilter, Criteria)>,
        references: &[Reference],
    ) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "SELECT ");
        sql.answers(SqlType::Bool);
        if let Some((filter, asked)) = &sought {
            sql.push("EXISTS (SELECT 1");
            sql.push(&texts(entity).from);
            let conditions = asked.conditions.clone();
            held(entity, filter, conditions, " WHERE ", &mut sql);
            if asked.is_ordered() {
                ordered(entity, filter, asked.clone(), &mut sql);
            }
            sql.push(")");
        } else {
            sql.push("false");
        }
        for reference in references {
            sql.push(", ");
            sql.answers(SqlType::Bool);
            if let Some((filter, asked)) = sought.as_ref().filter(|_| reference.unchanged) {
                let holds = (reference.column(), |sql: &mut Sql| reference.value(sql));
                let conditions = asked.conditions.clone();
                stands(entity, filter, holds, conditions, "", &mut sql);
                sql.push(" OR ");
            }
            found_by(reference, &reference.reaches(), "", &mut sql);
            sql.push(", ");
            sql.answers(SqlType::Bool);
            found_by(reference, &RowFilter::unscoped(), "", &mut sql);
        }
        sql.ended(Kind::Read, "SELECT")
    }
}

impl Statement {
    /// The one inserting `row`, which `filter` says how its caller may leave: it answers the row,
    /// and whether it is kept.
    pub fn insert(entity: &'static EntityInfo, filter: RowFilter, row: Changeset) -> Self {
        let references = Reference::all(entity, &filter, &row, None);
        let sql = inserting(entity, row, &[], references);
        answering(entity, filter.split().1, "INSERT", sql)
    }

    /// The same, and nothing where a live row holds what it gives `key`.
    pub fn insert_unless_met(
        entity: &'static EntityInfo,
        filter: RowFilter,
        row: Changeset,
        key: &[ColumnName],
    ) -> Self {
        let references = Reference::all(entity, &filter, &row, None);
        let mut sql = inserting(entity, row, key, references);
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
        let (said, mut unsaid) = (row.said(entity), Vec::from_iter(entity.columns));
        unsaid.retain(|column| column.nullable && !said.contains(&column.field));
        let mut references = Reference::all(entity, &filter, &row, None);
        for reference in Reference::all(entity, &met, &changes, Some((&row, key))) {
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
        let mut sql = inserting(entity, row, key, references);
        sql.gives(unsaid);
        sql.push(" DO UPDATE SET ");
        sets(entity, changes, &mut sql);
        // Of the live ones, though its index holds no other: one of every row may stand beside it.
        let (met, updated) = met.split();
        held(entity, &met, Vec::new(), " WHERE ", &mut sql);
        sql.push(" RETURNING ");
        sql.reads(entity);
        sql.push(&texts.columns);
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
        let mut references = Reference::all(entity, &filter, &changes, None);
        for reference in &mut references {
            reference.unchanged = true;
        }
        let mut sql = Sql::starting(entity, entity.table.name, &texts(entity).update);
        sets(entity, changes, &mut sql);
        let (filter, left) = filter.split();
        let joint = asking(&references, " WHERE ", &mut sql);
        held(entity, &filter, asked.conditions, joint, &mut sql);
        sql.points(references);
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
        let references = Reference::all(entity, &filter, &changes, None);
        let (filter, left) = filter.split();
        let mut sql = Sql::starting(entity, entity.table.name, "");
        let tallied = !left.is_always();
        // The lock an update of its own takes: a row pointing to one of them is not kept waiting.
        let lock = asked.is_ordered().then_some(" FOR NO KEY UPDATE");
        let apart = found(entity, filter, asked, &references, lock, tallied, &mut sql);
        sql.push(&texts.update);
        sets(entity, changes, &mut sql);
        kept_to(entity, apart, &references, " FROM", &mut sql);
        sql.points(references);
        if tallied {
            sql.push(" RETURNING ");
            judged(left, &mut sql);
            tally(&mut sql);
        }
        sql.ended(Kind::Write, "UPDATE")
    }

    /// The one erasing the rows of `entity` that `filter` reaches and `asked` asks for: the foreign
    /// keys of the tables pointing to it say what becomes of theirs.
    pub fn delete(entity: &'static EntityInfo, filter: RowFilter, asked: Criteria) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "");
        let lock = asked.is_ordered().then_some(LOCKED);
        let apart = found(entity, filter, asked, &[], lock, false, &mut sql);
        sql.push(&texts(entity).delete);
        kept_to(entity, apart, &[], " USING", &mut sql);
        sql.ended(Kind::Write, "DELETE")
    }

    /// The one saying that the live rows of `entity` that `filter` reaches and `asked` asks for are
    /// deleted since `at`, once no transaction is left writing one more that points to them. It
    /// answers of each the columns `pointed`, by which others may.
    pub fn soft_delete(
        entity: &'static EntityInfo,
        filter: RowFilter,
        asked: Criteria,
        at: Timestamp,
        pointed: &[Pointed],
    ) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "");
        // An update's own lock lets a row pointing to them in, by an entity of another binary too.
        let apart = found(entity, filter, asked, &[], Some(LOCKED), false, &mut sql);
        sql.push(&texts(entity).update);
        sets(entity, stamped(entity, Value::Timestamp(at), at), &mut sql);
        kept_to(entity, apart, &[], " FROM", &mut sql);
        let mut joint = " RETURNING ";
        for (column, _) in pointed {
            sql.push(joint);
            answer(column, &mut sql);
            joint = ", ";
        }
        sql.ended(Kind::Write, "UPDATE")
    }

    /// The one giving back, at `at`, the deleted rows of `entity` that `filter` reaches and `asked`
    /// asks for. It answers the key of each, since when it was deleted, then the columns `pointed`.
    pub fn restore(
        entity: &'static EntityInfo,
        filter: RowFilter,
        asked: Criteria,
        at: Timestamp,
        pointed: &[Pointed],
    ) -> Self {
        let mut sql = Sql::starting(entity, entity.table.name, "");
        let lock = asked.is_ordered().then_some(LOCKED);
        let apart = found(entity, filter, asked, &[], lock, false, &mut sql);
        given_back(entity, at, &mut sql);
        kept_to(entity, apart, &[], " FROM", &mut sql);
        restored(entity, pointed, sql)
    }

    /// The one giving back, at `at`, the rows of `entity` whose `relation` points to one of `rows`,
    /// each what its key finds one by, and that are deleted since the instant beside it. It answers
    /// them as [`restore`](Self::restore) does.
    pub fn restore_pointing(
        entity: &'static EntityInfo,
        relation: &RelationInfo,
        rows: impl IntoIterator<Item = (Value, Timestamp)>,
        at: Timestamp,
        pointed: &[Pointed],
    ) -> Self {
        let rows = rows.into_iter();
        let (keys, since) = rows
            .map(|(key, since)| (key, Value::Timestamp(since)))
            .unzip();
        let mut sql = Sql::starting(entity, entity.table.name, "");
        given_back(entity, at, &mut sql);
        let key = &entity.columns[relation.key];
        sql.push(" FROM ");
        let undone = [
            Value::List(&key.sql, keys),
            Value::List(&SqlType::Timestamp, since),
        ];
        unnested(undone, &mut sql);
        sql.push(" AS nestrs_undone (key, since) WHERE ");
        sql.column(key.name);
        sql.push(concat!(operator!("="), "nestrs_undone.key"));
        if let Some(deleted) = entity.deleted_at {
            sql.push(" AND ");
            sql.column(entity.columns[deleted].name);
            sql.push(concat!(operator!("="), "nestrs_undone.since"));
        }
        restored(entity, pointed, sql)
    }

    /// The one deleting again the live rows of `entity`, their key one of `keys`, that point by the
    /// relation of `over` to a deleted one: since that one was, so that they come back with it.
    pub fn held_back(entity: &'static EntityInfo, keys: &[Vec<Value>], over: Over) -> Self {
        let ((from, relation), deleted) = over;
        let target = (relation.target)();
        let mut sql = Sql::starting(entity, entity.table.name, &texts(entity).update);
        if let Some(deleted) = entity.deleted_at {
            sql.name(entity.columns[deleted].name);
        }
        sql.push(" = nestrs_over.since FROM (SELECT ");
        sql.name(relation.found_by().name);
        sql.push(", ");
        sql.name(deleted);
        sql.push(" FROM ");
        sql.table(&texts(target).table);
        sql.push(") AS nestrs_over (key, since) WHERE nestrs_over.since IS NOT NULL AND ");
        sql.column(from.columns[relation.key].name);
        sql.push(concat!(operator!("="), "nestrs_over.key"));
        live_among(entity, keys, " AND ", &mut sql);
        sql.ended(Kind::Write, "UPDATE")
    }
}

/// Write that rows of `entity` are deleted no more, since `at`.
fn given_back(entity: &'static EntityInfo, at: Timestamp, sql: &mut Sql) {
    sql.push(&texts(entity).update);
    let changes = stamped(entity, Value::Null(SqlType::Timestamp), at);
    sets(entity, changes, sql);
}

/// The write `sql` is, answering the key of each row, since when it was deleted, then the columns
/// `pointed`.
fn restored(entity: &'static EntityInfo, pointed: &[Pointed], mut sql: Sql) -> Statement {
    let mut joint = " RETURNING ";
    for place in entity.key {
        sql.push(joint);
        answer(&entity.columns[*place], &mut sql);
        joint = ", ";
    }
    if let Some(deleted) = entity.deleted_at {
        sql.push(", ");
        sql.off(Row::Old, |sql| answer(&entity.columns[deleted], sql));
    }
    for (column, _) in pointed {
        sql.push(", ");
        answer(column, &mut sql);
    }
    sql.ended(Kind::Write, "UPDATE")
}

/// Write `column`, which each row it answers then holds.
fn answer(column: &ColumnInfo, sql: &mut Sql) {
    sql.answers(column.sql);
    sql.column(column.name);
    sql.push(column.sql.cast());
}

/// What a soft delete, or what undoes one, sets in a row of `entity` at `at`.
fn stamped(entity: &'static EntityInfo, deleted: Value, at: Timestamp) -> Changeset {
    let mut changes = Changeset::default();
    if let Some(place) = entity.deleted_at {
        changes.fill(entity.columns[place].name, deleted);
    }
    if let Some(place) = entity.updated_at {
        changes.fill(entity.columns[place].name, Value::Timestamp(at));
    }
    changes
}

/// Keep a write to the rows [`found`]: the ones locked, whose name `joined` brings in, or those it
/// left `apart`, asked beside the rows its `references` point to.
fn kept_to(
    entity: &'static EntityInfo,
    apart: Option<(RowFilter, Vec<Node>)>,
    references: &[Reference],
    joined: &'static str,
    sql: &mut Sql,
) {
    match apart {
        None => {
            sql.push(joined);
            sql.push(" nestrs_met WHERE ");
            sql.push(&texts(entity).met);
        }
        Some((filter, conditions)) => {
            let joint = asking(references, " WHERE ", sql);
            held(entity, &filter, conditions, joint, sql);
        }
    }
}

/// The lock a row erased takes, which one pointing to it waits for.
const LOCKED: &str = " FOR UPDATE";

/// Start a write of many rows: with those it finds locked under the name `nestrs_met`, where it
/// takes a `lock` of them first, the rows its `references` point to asked before them; and else
/// with nothing, what finds them being handed back; then with the name its `tallied` answer is read
/// by.
fn found(
    entity: &'static EntityInfo,
    filter: RowFilter,
    mut asked: Criteria,
    references: &[Reference],
    lock: Option<&'static str>,
    tallied: bool,
    sql: &mut Sql,
) -> Option<(RowFilter, Vec<Node>)> {
    let conditions = mem::take(&mut asked.conditions);
    let mut joint = "WITH ";
    let mut apart = None;
    if let Some(lock) = lock {
        let texts = texts(entity);
        sql.push("WITH nestrs_met AS MATERIALIZED (SELECT ");
        sql.push(&texts.key);
        sql.push(&texts.from);
        let next = asking(references, " WHERE ", sql);
        held(entity, &filter, conditions, next, sql);
        ordered(entity, &filter, asked, sql);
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
    sql.push(") SELECT pg_catalog.count(*), pg_catalog.count(*) FILTER (WHERE NOT kept)");
    sql.push(" FROM nestrs_left");
    sql.answers(SqlType::BigInt);
    sql.answers(SqlType::BigInt);
}

/// Write whether a row meets `left`, an unknown being a no.
fn judged(left: ErasedCondition, sql: &mut Sql) {
    sql.push("(");
    sql.ruled(|sql| left.0.write(sql));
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
    sql.reads(entity);
    sql.push(&texts(entity).columns);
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
                         database: give it with `.set`, or name a key `New…` gives";

const NULL: &str = "a null meets no row, so each call would insert one more: give it, or insert \
                    it alone";

const DELETED: &str = "a row is met among the live ones, and this one is inserted deleted: \
                       insert it alone";

/// The insert of `row`, a column it does not set being the database's to give, up to what it
/// does where a live row holds what it gives `key`, if any is named. It inserts nothing where one of
/// `references` points to no row it may.
fn inserting(
    entity: &'static EntityInfo,
    mut row: Changeset,
    key: &[ColumnName],
    references: Vec<Reference>,
) -> Sql {
    let texts = texts(entity);
    let given = entity.columns.iter().enumerate();
    let given = given.filter_map(|(place, column)| {
        let met = key.contains(&column.name);
        let deleted = !key.is_empty() && entity.deleted_at == Some(place);
        let refused = |why| Expr::Value(Value::Refused(SqlType::Text, why));
        let given = match row.take(column.name).next() {
            Some(change) if deleted && !change.is_null() => refused(DELETED),
            Some(change) if met && change.is_null() => refused(NULL),
            Some(change) => change.to,
            None if met => refused(NOT_GIVEN),
            None => return None,
        };
        Some((place, given))
    });
    let given: Vec<(usize, Expr)> = given.collect();
    let mut sql = Sql::starting(entity, entity.table.name, &texts.insert);
    let mut joint = " (";
    for (place, _) in &given {
        sql.push(joint);
        sql.name(entity.columns[*place].name);
        joint = ", ";
    }
    // A row of `VALUES` takes no condition.
    joint = match references.is_empty() {
        true => ") VALUES (",
        false => ") SELECT ",
    };
    if given.is_empty() {
        sql.push(" DEFAULT VALUES");
    }
    let closed = !given.is_empty() && references.is_empty();
    for (place, given) in given {
        sql.push(joint);
        sql.writes(Some(place));
        given.write(&mut sql);
        joint = ", ";
    }
    sql.writes(None);
    if closed {
        sql.push(")");
    }
    // An aggregate a caller's SQL calls answers a row whatever a `WHERE` says.
    asking(&references, " HAVING ", &mut sql);
    sql.points(references);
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
            &RowFilter::unscoped(),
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

/// Which of `places` of `entity` stands at `at` in a text that reads them off `row` from `start` on:
/// none past them.
pub(crate) fn column_at(
    (entity, mut places): (&EntityInfo, Range<usize>),
    (row, start): (Row, usize),
    at: usize,
) -> Option<usize> {
    let mut end = start;
    places.find(|place| {
        end += Selected(row, &entity.columns[*place]).to_string().len() + ", ".len();
        at < end
    })
}
