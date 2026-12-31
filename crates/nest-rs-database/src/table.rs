//! [`Table`] — the table an entity's rows stand in, and the statements that read and write
//! them: nothing else writes its name, and none finds a row of it without a [`RowFilter`].

use std::fmt;
use std::mem;
use std::ops::Range;
use std::sync::OnceLock;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::Node;
use crate::criteria::{Criteria, LEFT_OUT, Member, names};
use crate::entity::{ColumnInfo, EntityInfo};
use crate::erased_condition::ErasedCondition;
use crate::expression::Expr;
use crate::inventory::{self, Over, Pointed, Pointer};
use crate::reference::Reference;
use crate::relation::{Origin, Related};
use crate::relation_info::RelationInfo;
use crate::row_filter::{ANSWERED_ALONE, LIVE_ALONE, Reaches, RowFilter};
use crate::sql::{ROW, Row, Selected, Sql, operator, quoted};
use crate::statement::{Kind, ReadFor, Statement};
use crate::subquery::Subquery;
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
    /// An insert of many rows, each told by its place: up to what holds them.
    merge: String,
    /// Whether an upsert inserted the row it answers.
    inserted: String,
    update: String,
    delete: String,
    /// The columns of its key.
    key: String,
    /// What those locked under the name `nestrs_met` call theirs.
    met_key: String,
    /// Whether a row is one of them.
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

    /// Its name, as its entity gives it.
    pub const fn name(&self) -> &'static str {
        self.name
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
        let key: Vec<String> = key.map(|name| format!("{ROW}.\"{name}\"")).collect();
        let met_key: Vec<String> = (0..key.len()).map(|at| format!("nestrs_k{at}")).collect();
        let met = key.iter().zip(&met_key);
        let met = met.map(|(key, met)| format!("{key}{}nestrs_met.{met}", operator!("=")));
        Texts {
            columns: columns.join(", "),
            from: format!(" FROM {table} AS {ROW}"),
            insert: format!("INSERT INTO {table} AS {ROW}"),
            merge: format!("MERGE INTO {table} AS {ROW} USING "),
            inserted: format!("old.\"{}\" IS NULL", entity.columns[entity.key[0]].name),
            update: format!("UPDATE {table} AS {ROW} SET "),
            delete: format!("DELETE FROM {table} AS {ROW}"),
            key: key.join(", "),
            met: met.collect::<Vec<_>>().join(" AND "),
            met_key: met_key.join(", "),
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
        let mut sql = Sql::starting(Kind::Read, entity, filter.reaches, "SELECT ");
        sql.locking(asked.locks());
        let joins = selecting(entity, &filter, &mut asked, &mut sql);
        sql.push(&texts(entity).from);
        finding(entity, &filter, (joins, None), asked, &mut sql);
        sql.ended("SELECT")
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
            Kind::Read,
            entity,
            filter.reaches,
            "SELECT nestrs_rows.*, nestrs_from.nestrs_key FROM ",
        );
        unnested([Value::List(&column.sql, keys)], &mut sql);
        sql.push(" AS nestrs_from (nestrs_key) CROSS JOIN LATERAL (SELECT ");
        let joins = selecting(entity, &filter, &mut asked, &mut sql);
        sql.push(&texts(entity).from);
        finding(entity, &filter, (joins, Some(far)), asked, &mut sql);
        sql.push(") AS nestrs_rows");
        let from = sql.width();
        sql.answers(column.sql);
        (sql.ended("SELECT"), from)
    }

    /// The one answering whether `filter` reaches a row of `entity` that `asked` asks for.
    pub fn exists(entity: &'static EntityInfo, filter: RowFilter, mut asked: Criteria) -> Self {
        let mut sql = Sql::starting(
            Kind::Read,
            entity,
            filter.reaches,
            "SELECT EXISTS (SELECT 1",
        );
        sql.answers(SqlType::Bool);
        sql.push(&texts(entity).from);
        asked.any();
        finding(entity, &filter, (Vec::new(), None), asked, &mut sql);
        sql.push(")");
        sql.ended("SELECT")
    }

    /// The one answering which of `keys` are the key of a row of `entity` that `filter` reaches.
    pub(crate) fn keys_reached(
        entity: &'static EntityInfo,
        filter: &RowFilter,
        keys: &[Vec<Value>],
    ) -> Self {
        let mut sql = Sql::starting(Kind::Read, entity, filter.reaches, "");
        keyed(entity, "SELECT ", &mut sql);
        sql.push(&texts(entity).from);
        one_of(entity, filter, keys, " WHERE ", &mut sql);
        sql.ended("SELECT")
    }

    /// The one answering what `groups` asks of the rows of `entity` that `filter` reaches and `asked`
    /// asks for: group by group where it says keys, or else all together.
    pub fn groups(
        entity: &'static EntityInfo,
        filter: RowFilter,
        asked: Criteria,
        groups: Criteria,
    ) -> Self {
        let mut sql = Sql::starting(Kind::Read, entity, filter.reaches, "SELECT ");
        let answering = |groups: &mut Criteria, sql: &mut Sql| {
            selecting(entity, &filter, groups, sql);
        };
        by_group((entity, &filter), asked, groups, answering, &mut sql);
        sql.ended("SELECT")
    }

    /// The one answering the values that `sides` do, one side after the other, each but the first saying
    /// whether a row alike one before it is left out: in the order `asked` says and within its bounds, or
    /// how many they are where they are `counted`.
    pub fn union(sides: Vec<(bool, Subquery)>, asked: Criteria, counted: bool) -> Self {
        let first = &sides[0].1;
        let (entity, whole) = (first.entity, first.is_whole());
        let answered = first.answered().into_owned();
        let names = names(&answered);
        let head = if counted {
            "SELECT pg_catalog.count(*) FROM (SELECT 1 FROM ("
        } else {
            "SELECT "
        };
        let mut sql = Sql::starting(Kind::Read, entity, ANSWERED_ALONE, head);
        if counted {
            sql.answers(SqlType::BigInt);
        } else {
            if whole {
                let read = united_by(entity, &sides, &sql);
                reading(entity, read, &mut sql);
            } else {
                for (name, member) in names.iter().zip(&answered) {
                    sql.computed(Expr::Column(*name), member.sql());
                }
            }
            sql.push(" FROM (");
        }
        // Two rows of one key are one row.
        let last: Vec<Expr> = if whole {
            entity.by_key().collect()
        } else {
            names.iter().copied().map(Expr::Column).collect()
        };
        // The texts of one column alone are of one collation for sure.
        let text = |member: &Member| member.sql() == SqlType::Text;
        let collated = !whole && answered.iter().any(text);
        // The server reads every row of each side for a page of them all, which the first of each make.
        let all = sides.iter().all(|(distinct, _)| !distinct);
        let first = all.then(|| asked.of_each_side(&names)).flatten();
        for (place, (distinct, select)) in sides.into_iter().enumerate() {
            sql.push(match (place, distinct) {
                (0, _) => "",
                (_, true) => " UNION ",
                (_, false) => " UNION ALL ",
            });
            let bounded = select.is_bounded();
            if collated {
                let values = names.iter().zip(&answered);
                one_collation(select, values, &mut sql);
            } else {
                inside(select, &mut sql);
            }
            if let Some(first) = first.clone().filter(|_| !bounded) {
                first.write_order(last.clone(), &mut sql, |by, sql| {
                    let place = names.iter().position(|name| by.plain() == Some(*name));
                    sql.nth(place.map_or(1, |place| place + 1));
                });
            }
            sql.push(")");
        }
        let row = sql.row();
        sql.called(")", row);
        listing(names.iter(), &mut sql);
        asked.write_order(last, &mut sql, |by, sql| by.write(sql));
        if counted {
            let counted = sql.another();
            sql.called(")", counted);
        }
        sql.ended("SELECT")
    }

    /// The one answering whether there are rows of `entity` that `asked` asks for and `filter`
    /// reaches none of them. Deleted ones count, which the index of a key may hold too.
    pub fn hidden(entity: &'static EntityInfo, filter: RowFilter, asked: Criteria) -> Self {
        let mut sql = Sql::starting(
            Kind::Read,
            entity,
            filter.reaches,
            "SELECT EXISTS (SELECT 1",
        );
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
        sql.ended("SELECT")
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
        let mut sql = Sql::starting(Kind::Read, entity, LIVE_ALONE, head);
        sql.name(deleted);
        sql.push(" FROM ");
        let row = sql.table(&texts(target).table);
        sql.push(" WHERE ");
        sql.off(row, |sql| sql.column(relation.found_by().name));
        sql.push(concat!(operator!("="), "ANY (SELECT "));
        sql.column(from.columns[relation.key].name);
        sql.push(&texts(entity).from);
        one_of(entity, &RowFilter::unscoped(), keys, " WHERE ", &mut sql);
        // What a soft delete takes of a row that others point to conflicts with it.
        sql.push(") FOR KEY SHARE) SELECT EXISTS (SELECT 1 FROM nestrs_over WHERE ");
        sql.name(deleted);
        sql.push(" IS NOT NULL)");
        sql.answers(SqlType::Bool);
        sql.ended("SELECT")
    }
}

/// For whom the rows of `entity` that `sides` answer whole are read, as [`RowFilter::read_by`] says it
/// of each: asked of them all where one side says less than that they may read its own.
fn united_by(
    entity: &'static EntityInfo,
    sides: &[(bool, Subquery)],
    sql: &Sql,
) -> Option<(ReadFor, ErasedCondition)> {
    let filters = sides.iter().filter_map(|(_, side)| side.filter(sql).ok());
    let each: Vec<_> = filters.map(|filter| filter.read_by(entity)).collect();
    let told = |by: &Option<(ReadFor, _)>| by.as_ref().is_some_and(|(read, _)| !read.asked);
    let asked = !each.iter().all(told);
    let (read, readable) = each.into_iter().flatten().next()?;
    Some((ReadFor { asked, ..read }, readable))
}

/// That a row holds the key it is reached from.
const OF_KEY: &str = concat!(operator!("="), "nestrs_from.nestrs_key");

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
        let by = match sql.locks() {
            true => filter.answered_to(entity),
            false => filter.read_by(entity),
        };
        reading(entity, by, sql);
    }
    let (mut joins, members) = (Vec::new(), mem::take(&mut asked.members));
    beside((entity, from), members, &mut joins, sql);
    if asked.walks {
        let key = entity.key.iter().map(|place| match from {
            Some(from) => from + place,
            // It may not be one of the values chosen, which are read before it.
            None => {
                let last = sql.width();
                sql.reads_column(entity, *place);
                last
            }
        });
        let key = key.collect();
        sql.keyed_at(key);
    }
    joins
}

/// Write `members` of the row read here, one of `entity` whose values start at `from` where all are
/// answered. Name in `joins` those they join to it, and say what they read apart for it.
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
        if related.is_apart() || sql.locks() {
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
        let (target, within) = ((related.target)(), mem::take(&mut related.asked.members));
        let (near, row, by) = (sql.row(), sql.another(), target.place(related.far));
        joins.push(Join {
            related,
            near,
            beneath: (from.unwrap_or(0) > 0).then(|| entity.columns[entity.key[0]].name),
            row,
        });
        sql.joined((target, by), |sql| {
            let from = Some(sql.width());
            sql.off(row, |sql| {
                (0..target.columns.len()).for_each(|place| sql.reads_column(target, place));
                beside((target, from), within, joins, sql);
            });
        });
    }
}

/// Write what `groups` asks of the rows of `entity` that `filter` reaches and `asked` asks for, read
/// under the name of the row read here: what it answers of each group as `answering` does.
fn by_group(
    (entity, filter): (&'static EntityInfo, &RowFilter),
    mut asked: Criteria,
    mut groups: Criteria,
    answering: impl FnOnce(&mut Criteria, &mut Sql),
    sql: &mut Sql,
) {
    let keys: Vec<_> = groups.keys().cloned().collect();
    // A server asks a `HAVING` of no aggregate among the conditions, and may add up below a join:
    // of a row they leave out too.
    let narrowed = is_narrowed(entity, filter) || !asked.conditions.is_empty();
    let fenced = !keys.is_empty() && groups.can_fail() && narrowed;
    answering(&mut groups, sql);
    let conditions = mem::take(&mut asked.conditions);
    let meeting = |sql: &mut Sql| held(entity, filter, conditions, " WHERE ", sql);
    let (bounded, row) = (asked.counts_off(), sql.row());
    sql.push(" FROM ");
    if bounded || fenced {
        let fence = if bounded {
            ""
        } else {
            asked.bare();
            " OFFSET 0"
        };
        whole((entity, filter), meeting, asked, sql);
        sql.push(fence);
        sql.called(")", row);
    } else {
        sql.called(&texts(entity).table, row);
        meeting(sql);
    }
    grouped(&keys, groups, sql);
}

/// Write `select`, a side of a union, from its `(` on, each text among its `values` under the collation
/// of the database: two sides that sort by one of their own would each give a page other rows.
fn one_collation<'v>(
    select: Subquery,
    values: impl Iterator<Item = (&'v ColumnName, &'v Member)> + Clone,
    sql: &mut Sql,
) {
    let row = sql.another();
    let mut joint = "(SELECT ";
    sql.off(row, |sql| {
        for (name, member) in values.clone() {
            sql.push(joint);
            sql.column(*name);
            if member.sql() == SqlType::Text {
                sql.push(" COLLATE pg_catalog.\"default\"");
            }
            joint = ", ";
        }
    });
    sql.push(" FROM ");
    inside(select, sql);
    sql.called(")", row);
    listing(values.map(|(name, _)| name), sql);
}

/// Write `names`, the columns of what is called last, between parentheses.
fn listing<'n>(names: impl Iterator<Item = &'n ColumnName>, sql: &mut Sql) {
    let mut joint = " (";
    for name in names {
        sql.push(joint);
        sql.name(*name);
        joint = ", ";
    }
    sql.push(")");
}

const NO_VALUE: &str = "a select inside a statement answers values, and no row of a relation";

/// Write `members`, values of the row read here, or of the group, each bare.
fn values(members: Vec<Member>, sql: &mut Sql) {
    let mut joint = "";
    for member in members {
        sql.push(joint);
        match member {
            Member::Value(by, _) => by.write(sql),
            Member::Related(_) => sql.bind(Value::Refused(SqlType::Bool, NO_VALUE)),
        }
        joint = ", ";
    }
}

/// Write `select` from its `(` on, or say why the statement holding it is never sent.
fn inner(select: Subquery, sql: &mut Sql) -> Result<(), &'static str> {
    let filter = select.filter(sql)?;
    let Subquery {
        entity,
        mut asked,
        groups,
        ..
    } = select;
    let row = sql.another();
    sql.push("(SELECT ");
    let select = |sql: &mut Sql| {
        if let Some(mut groups) = groups {
            groups.unordered();
            let answering = |groups: &mut Criteria, sql: &mut Sql| {
                values(mem::take(&mut groups.members), sql);
            };
            return by_group((entity, &filter), asked, *groups, answering, sql);
        }
        asked.unordered();
        // Compared with, a value may be computed of a row before what else that row meets is asked.
        let members = asked.answered(entity).into_owned();
        let fenced = members.iter().any(Member::can_fail) && !asked.counts_off();
        values(members, sql);
        sql.push(" FROM ");
        sql.called(&texts(entity).table, row);
        finding(entity, &filter, (Vec::new(), None), asked, sql);
        if fenced {
            sql.push(" OFFSET 0");
        }
    };
    sql.off(row, |sql| sql.reaching(filter.reaches, select));
    Ok(())
}

/// Write `select` from its `(` on, or its refusal.
fn inside(select: Subquery, sql: &mut Sql) {
    if let Err(why) = inner(select, sql) {
        sql.bind(Value::Refused(SqlType::Bool, why));
    }
}

/// What the value of a select a condition looks in is called.
const V: ColumnName = ColumnName::new("nestrs_v");

/// Write that what is read is each value `select` answers, under the name of `row`, and then which.
fn each(select: Subquery, row: Row, sql: &mut Sql) {
    sql.push(" FROM ");
    inside(select, sql);
    sql.called(")", row);
    sql.push(" (nestrs_v) WHERE ");
}

/// Write whether `held`, which may be null where `nullable`, is one of the values `select` answers:
/// what it is of a list of them, the nulls of which are none.
pub(crate) fn among(mut held: Expr, nullable: bool, select: Subquery, sql: &mut Sql) {
    if nullable && sql.locks() && !sql.is_of_a_group() {
        // Joined to nothing, an `ANY` reads every value for each row, past what the server hashes.
        sql.push("NOT ");
        return sql.negated(|sql| outside(held, select, sql));
    }
    let mut value = Expr::Column(V);
    if held.is_caseless() || select.is_caseless() {
        (held, value) = (held.caseless(), value.caseless());
    }
    let row = sql.another();
    if nullable {
        held.write(sql);
        sql.push(concat!(operator!("="), "ANY (SELECT "));
        sql.off(row, |sql| value.write(sql));
        each(select, row, sql);
        sql.off(row, |sql| sql.column(V));
        sql.push(" IS NOT NULL)");
        return;
    }
    sql.push("EXISTS (SELECT 1");
    each(select, row, sql);
    sql.off(row, |sql| value.write(sql));
    sql.push(operator!("="));
    held.write(sql);
    closed(sql);
}

/// Write that `held`, which may be null, is none of the values `select` answers.
pub(crate) fn outside(held: Expr, select: Subquery, sql: &mut Sql) {
    // The server joins to a `NOT EXISTS`, and asks a `NOT … ANY` for each row once it holds more values
    // than it hashes: `.claude/upstream/postgresql.md`.
    sql.negated(|sql| {
        sql.push("(NOT (");
        among(held.clone(), false, select.clone(), sql);
        sql.push(") AND (");
        held.write(sql);
        sql.push(" IS NOT NULL OR NOT (EXISTS (SELECT 1");
        let row = sql.another();
        each(select, row, sql);
        sql.off(row, |sql| sql.column(V));
        // Unknown of a null, as `NOT` keeps it.
        sql.push(" IS NOT NULL)) OR NULL))");
    });
}

/// Write the one value `select` answers.
pub(crate) fn scalar(select: Subquery, sql: &mut Sql) {
    inside(select, sql);
    sql.push(")");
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
    sql.groups(|sql| {
        let mut joint = " HAVING ";
        for condition in mem::take(&mut groups.conditions) {
            sql.push(joint);
            condition.write(sql);
            joint = " AND ";
        }
        groups.write_order(keys.iter().cloned(), sql, write);
    });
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
    for join in &joins {
        join.write(sql);
    }
    // The `ON` of one reads no row joined after it.
    sql.joins(joins);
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
pub(crate) struct Join {
    pub(crate) related: Related,
    /// What the row it is related to is called.
    pub(crate) near: Row,
    /// The key of that row, where it is a joined one, which may be absent.
    beneath: Option<ColumnName>,
    /// What it is called.
    pub(crate) row: Row,
}

const SEVERAL: &str =
    "a relation to one row goes by a column that several may hold: mark it unique";

impl Join {
    /// Bring in the row it is related to, where there is one its reader may read: asked of anywhere
    /// but here, what holds it to them would take the row it is added to away.
    fn write(&self, sql: &mut Sql) {
        let Related {
            near: held,
            far,
            target,
            asked,
            ..
        } = &self.related;
        let entity = target();
        sql.push(if self.related.needed {
            " JOIN "
        } else {
            " LEFT JOIN "
        });
        sql.called(&texts(entity).table, self.row);
        sql.push(" ON ");
        if !entity.is_unique(&[*far]) {
            sql.bind(Value::Refused(SqlType::Bool, SEVERAL));
            sql.push(" AND ");
        }
        // The key it holds is none where it is absent, and Postgres may take it for the one the
        // filter of that row asks for: `.claude/upstream/postgresql.md`.
        if let Some(key) = self.beneath {
            sql.off(self.near, |sql| sql.column(key));
            sql.push(" IS NOT NULL AND ");
        }
        let holds = |sql: &mut Sql| sql.off(self.near, |sql| sql.column(*held));
        let filter = reachable(entity, sql);
        let conditions = asked.conditions.clone();
        sql.off(self.row, |sql| {
            holding(entity, &filter, (*far, holds), conditions, sql);
        });
    }
}

/// The rows of `entity` that a relation written here reaches: the live ones, and the deleted too where a
/// rule bars what it finds, or a soft delete would lift the bar.
fn reachable(entity: &'static EntityInfo, sql: &Sql) -> RowFilter {
    let filter = RowFilter::reached(entity, sql.reaches());
    match sql.bars() {
        true => filter.with_deleted(),
        false => filter,
    }
}

/// Write the columns of a row of `entity`, then, where its statement does not hold it to that and it
/// does not say it alone, whether the one it is read `by` may read it.
fn reading(entity: &'static EntityInfo, by: Option<(ReadFor, ErasedCondition)>, sql: &mut Sql) {
    sql.reads(entity);
    sql.push(&texts(entity).columns);
    let Some((read, readable)) = by else {
        return;
    };
    if read.asked {
        sql.answers(SqlType::Bool);
        sql.push(", ");
        match sql.found() {
            Some(found) => stood(entity, found, sql, |sql| judged(readable, sql)),
            None => judged(readable, sql),
        }
    }
    sql.read_for(read);
}

/// Where the server keeps the version of a row.
const CTID: ColumnName = ColumnName::new("ctid");

/// What `write` writes, where the version `found` of a row stood as the statement began or where the
/// statement inserts it, and null otherwise: a row is followed to the version another transaction leaves
/// it in, and the other tables are read as they were (`.claude/decisions/the-orm-walks-and-locks.md`).
fn stood(entity: &'static EntityInfo, found: Row, sql: &mut Sql, write: impl FnOnce(&mut Sql)) {
    sql.push("CASE WHEN ");
    sql.off(found, |sql| sql.column(CTID));
    sql.push(" IS NULL OR EXISTS (SELECT 1 FROM ");
    let row = sql.table(&texts(entity).table);
    let mut joint = " WHERE ";
    // Another part of the table counts its own.
    let key = entity.key.iter().map(|place| entity.columns[*place].name);
    for column in key.chain([CTID]) {
        sql.push(joint);
        sql.off(row, |sql| sql.column(column));
        sql.push(operator!("="));
        sql.off(found, |sql| sql.column(column));
        joint = " AND ";
    }
    sql.push(") THEN ");
    write(sql);
    sql.push(" END");
}

/// Keep to the rows of `entity` that `filter` reaches, which asks something of them, their key one of
/// `keys`, a value for each of its columns.
fn one_of(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    keys: &[Vec<Value>],
    joint: &'static str,
    sql: &mut Sql,
) {
    held(entity, filter, Vec::new(), joint, sql);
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
    for condition in sure {
        sql.push(joint);
        condition.write(sql);
        joint = " AND ";
    }
    if !fallible.is_empty() {
        sql.push(joint);
        shielded(entity, filter, sql, |sql| Node::All(fallible).write(sql));
    }
}

/// What `filter` asks of when a row of `entity` was deleted, where it asks something.
fn stamp(entity: &EntityInfo, filter: &RowFilter) -> Option<(ColumnName, &'static str)> {
    let (place, asked) = entity.deleted_at.zip(filter.deleted.asked())?;
    Some((entity.columns[place].name, asked))
}

/// Whether `filter` asks something of the rows of `entity`.
fn is_narrowed(entity: &EntityInfo, filter: &RowFilter) -> bool {
    !filter.own.is_always() || stamp(entity, filter).is_some()
}

/// Keep to the rows `filter` reaches, `joint` standing before what it asks, and answer whether it
/// asks something.
fn reached(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    mut joint: &'static str,
    sql: &mut Sql,
) -> bool {
    if let Some((deleted, asked)) = stamp(entity, filter) {
        sql.push(joint);
        sql.column(deleted);
        sql.push(asked);
        joint = " AND ";
    }
    if !filter.own.is_always() {
        sql.push(joint);
        sql.ruled(|sql| filter.own.0.clone().write(sql));
    }
    is_narrowed(entity, filter)
}

/// What `write` writes, which a row can fail, computed of those `filter` reaches alone: the server
/// asks what it likes first, and an error of a row its caller may not read would tell of it. So
/// would one of a deleted row, whoever asks (`.claude/upstream/postgresql.md`).
fn shielded(
    entity: &'static EntityInfo,
    filter: &RowFilter,
    sql: &mut Sql,
    write: impl FnOnce(&mut Sql),
) {
    sql.without_joined(|sql| {
        if !reached(entity, filter, "CASE WHEN ", sql) {
            return write(sql);
        }
        sql.push(" THEN ");
        write(sql);
        sql.push(" END");
    });
}

/// Write the order of `asked` and how many of the rows `filter` reaches it wants.
fn ordered(entity: &'static EntityInfo, filter: &RowFilter, asked: Criteria, sql: &mut Sql) {
    asked.write_order(entity.by_key(), sql, |by, sql| {
        if !by.can_fail() {
            by.write(sql);
        } else if filter.own.is_always() {
            // The server may sort the joined row before what holds it to its reader.
            sql.without_joined(|sql| by.write(sql));
        } else {
            shielded(entity, filter, sql, |sql| by.write(sql));
        }
    });
}

const CHOSEN: &str = "a rule asks no relation with an order or a bound: deleting the row it chooses would \
                      open what it closes. Say it of every row";

/// Whether a row `related` reaches is there, one its reader may read, and meets what is asked: false
/// where it reaches none.
pub(crate) fn related(related: Related, sql: &mut Sql) {
    let Related {
        near,
        far,
        target,
        mut asked,
        test,
        ..
    } = related;
    if sql.is_ruled() && asked.counts_off() {
        return sql.bind(Value::Refused(SqlType::Bool, CHOSEN));
    }
    if sql.is_found_by() && asked.left_out {
        return sql.bind(Value::Refused(SqlType::Bool, LEFT_OUT));
    }
    let (entity, points) = (target(), sql.row());
    let filter = reachable(entity, sql);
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
    closed(sql);
}

const OF_A_RULE: &str = "a rule asks a relation by `has` or by `exists`: a value of its rows is null, or \
                         counts one less, once a row is deleted, which would open it or lift it";

/// Write the value `related` asks of the rows it reaches: what the one there holds, null where there is
/// none, or what the many add up to.
pub(crate) fn valued(mut related: Related, sql: &mut Sql) {
    let members = mem::take(&mut related.asked.members);
    let kept = |member: &Member| member.value().is_some_and(Expr::is_kept);
    let joined = sql.joining(&related).filter(|_| members.iter().all(kept));
    let Related {
        near,
        far,
        target,
        many,
        mut asked,
        ..
    } = related;
    let (entity, points, bounded) = (target(), sql.row(), asked.counts_off());
    let several = !many && !bounded && !entity.is_unique(&[far]);
    let refused = [
        (sql.is_ruled(), OF_A_RULE),
        (sql.is_found_by() && asked.left_out, LEFT_OUT),
        (several, SEVERAL),
    ];
    if let Some((_, why)) = refused.into_iter().find(|(refused, _)| *refused) {
        return sql.bind(Value::Refused(SqlType::Bool, why));
    }
    // It is the row read beside this one, held to its reader already.
    if let Some(row) = joined {
        return sql.off(row, |sql| values(members, sql));
    }
    let (filter, row) = (reachable(entity, sql), sql.another());
    let conditions = mem::take(&mut asked.conditions);
    let holds = |sql: &mut Sql| sql.off(points, |sql| sql.column(near));
    let meeting = |sql: &mut Sql| {
        sql.push(" WHERE ");
        holding(entity, &filter, (far, holds), conditions, sql);
    };
    sql.push("(SELECT ");
    sql.off(row, |sql| {
        values(members, sql);
        sql.push(" FROM ");
        // What a list adds up to is of the rows its bounds keep.
        if many && bounded {
            whole((entity, &filter), meeting, asked, sql);
            return sql.called(")", row);
        }
        sql.called(&texts(entity).table, row);
        meeting(sql);
        ordered(entity, &filter, asked, sql);
    });
    sql.push(")");
}

/// Whether the row read here is one of those `origin` reaches: from one row alone, which its reader may
/// read, as the rows it reaches are.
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
    if sql.is_ruled() && asked.counts_off() {
        return sql.bind(Value::Refused(SqlType::Bool, CHOSEN));
    }
    let (entity, target, row) = (entity(), target(), sql.row());
    let (filter, keyed) = (reachable(entity, sql), vec![keyed]);
    if !asked.counts_off() {
        let holds = |sql: &mut Sql| sql.off(row, |sql| sql.column(far));
        return stands(entity, &filter, (near, holds), keyed, "", sql);
    }
    let conditions = mem::take(&mut asked.conditions);
    let again = sql.locks().then(|| conditions.clone());
    // An `EXISTS` of its own would choose them again for each row read.
    sql.push(if again.is_some() {
        "(EXISTS ("
    } else {
        "EXISTS ("
    });
    sql.push("SELECT 1 FROM ");
    let from = sql.table(&texts(entity).table);
    sql.push(" CROSS JOIN LATERAL ");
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
    // The key says it was chosen, and a row that changed while it was waited for keeps its key.
    if again.is_some() {
        sql.push(joint);
        sql.column(far);
        sql.push(operator!("="));
        sql.off(from, |sql| sql.column(near));
    }
    closed(sql);
    // Beside them, a column they name by hand would be one of those chosen.
    if let Some(again) = again {
        for condition in again {
            sql.push(" AND ");
            condition.write(sql);
        }
        sql.push(")");
    }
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
    closed(sql);
}

/// Close an `EXISTS` asked of a row found, which the server does not join to one it locks.
fn closed(sql: &mut Sql) {
    sql.push(if sql.locks() { ") IS TRUE" } else { ")" });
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

/// What a write takes of the row `reference` points to: what a soft delete takes of it conflicts with
/// this, and what an update of it takes does not.
fn locking(reference: &Reference) -> &'static str {
    let lock = reference.target().deleted_at.map(|_| " FOR KEY SHARE");
    lock.unwrap_or("")
}

/// Keep a write of many rows to where each of the keys they give points to a row it may, as
/// [`asking`] keeps one.
fn asking_each(references: Vec<(Reference, Vec<Value>)>, mut joint: &'static str, sql: &mut Sql) {
    for (reference, keys) in references {
        let keys = Value::List(&reference.entity.columns[reference.place].sql, keys);
        sql.push(joint);
        sql.push("NOT EXISTS (SELECT 1 FROM ");
        sql.writes(Some(reference.place));
        unnested([keys], sql);
        sql.writes(None);
        sql.push(" AS nestrs_from (nestrs_key) WHERE NOT ");
        let key = (reference.by.1.found_by().name, |sql: &mut Sql| {
            sql.push("nestrs_from.nestrs_key");
        });
        let lock = locking(&reference);
        stands(
            reference.target(),
            &reference.reaches(),
            key,
            Vec::new(),
            lock,
            sql,
        );
        sql.push(")");
        joint = " AND ";
    }
}

/// Keep a write to where each of `references` points to a row it may, `joint` standing before the
/// first, and answer what stands before anything else it asks.
fn asking(references: &[Reference], mut joint: &'static str, sql: &mut Sql) -> &'static str {
    for reference in references {
        sql.push(joint);
        if reference.unchanged {
            sql.push("(");
            sql.column(reference.column());
            sql.push(operator!("="));
            reference.value(sql);
            sql.push(" OR ");
        }
        found_by(reference, &reference.reaches(), locking(reference), sql);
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
        let reaches = sought.as_ref();
        let reaches = reaches.map_or(LIVE_ALONE, |(filter, _)| filter.reaches);
        let mut sql = Sql::starting(Kind::Read, entity, reaches, "SELECT ");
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
        sql.ended("SELECT")
    }
}

impl Statement {
    /// The one inserting `row`, which `filter` says how its caller may leave: it answers the row,
    /// and whether it is kept.
    pub fn insert(entity: &'static EntityInfo, filter: RowFilter, row: Changeset) -> Self {
        let references = Reference::all(entity, &filter, &row, None);
        let sql = inserting(entity, row, &[], references, filter.reaches);
        answering(entity, "", filter, "INSERT", sql)
    }

    /// The one inserting `rows`, each plain and setting the same columns, where every key they give
    /// points to a row it may: it answers each row, its place among them, whatever the order they
    /// come in, and whether it is kept.
    pub fn insert_many(
        entity: &'static EntityInfo,
        filter: RowFilter,
        rows: &[&Changeset],
    ) -> Self {
        let references = Reference::alike(references(entity, &filter, rows));
        let mut sql = Sql::starting(Kind::Write, entity, filter.reaches, &texts(entity).merge);
        let alone = references.is_empty();
        if !alone {
            sql.push("(SELECT * FROM ");
        }
        let Lists {
            held,
            names,
            columns,
        } = listed(entity, rows);
        sourced(NEW, Some(places(rows.len())), held, names, &mut sql);
        if !alone {
            asking_each(references, " WHERE ", &mut sql);
            sql.push(") AS nestrs_new");
        }
        sql.push(" ON false WHEN NOT MATCHED THEN INSERT");
        if columns.is_empty() {
            sql.push(" DEFAULT VALUES");
        } else {
            into(entity, &columns, &mut sql);
            sql.push(" VALUES (");
            given_by_lists(entity, columns, &mut sql);
            sql.push(")");
        }
        answering(entity, ", nestrs_new.nestrs_place", filter, "MERGE", sql)
    }

    /// The same, and nothing where a live row holds what it gives `key`.
    pub fn insert_unless_met(
        entity: &'static EntityInfo,
        filter: RowFilter,
        row: Changeset,
        key: &[ColumnName],
    ) -> Self {
        let references = Reference::all(entity, &filter, &row, None);
        let mut sql = inserting(entity, row, key, references, filter.reaches);
        sql.push(" DO NOTHING");
        answering(entity, "", filter, "INSERT", sql)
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
        let said = row.said(entity);
        let mut references = Reference::all(entity, &filter, &row, None);
        for reference in Reference::all(entity, &met, &changes, Some((&row, key))) {
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
        let sql = inserting(entity, row, key, references, filter.reaches);
        updating(entity, said, filter, met, changes, sql)
    }

    /// The one inserting those of `rows` no live row meets by what they give `key`, each plain, setting
    /// the same columns and giving it a value, where every key they give points to a row it may: it
    /// answers each row it inserts, and whether it is kept.
    pub fn insert_many_unless_met(
        entity: &'static EntityInfo,
        filter: RowFilter,
        rows: &[&Changeset],
        key: &[ColumnName],
    ) -> Self {
        let references = Reference::alike(references(entity, &filter, rows));
        let mut sql = inserting_many(entity, rows, key, references, filter.reaches);
        sql.push(" DO NOTHING");
        answering(entity, "", filter, "INSERT", sql)
    }

    /// The same, their caller saying the same columns of each, a live row holding what one gives `key`
    /// becoming what `changes` says, as [`insert_or_update`](Self::insert_or_update) does and answers.
    pub fn insert_many_or_update(
        entity: &'static EntityInfo,
        filter: RowFilter,
        rows: &[&Changeset],
        key: &[ColumnName],
        met: RowFilter,
        changes: Changeset,
    ) -> Self {
        let of_met = |row| Reference::all(entity, &met, &changes, Some((row, key)));
        let of_met = rows.iter().copied().flat_map(of_met);
        let references = Reference::alike(references(entity, &filter, rows).chain(of_met));
        let said = rows.first().map(|row| row.said(entity));
        let sql = inserting_many(entity, rows, key, references, filter.reaches);
        updating(entity, said.unwrap_or_default(), filter, met, changes, sql)
    }

    /// The one reading the rows that `filter` reaches and that `rows` meet, each by what it gives
    /// `key`: it answers each beside the place among them of the one it is met by.
    pub fn rows_met(
        entity: &'static EntityInfo,
        filter: &RowFilter,
        key: &[ColumnName],
        rows: &[&[Value]],
    ) -> Self {
        let texts = texts(entity);
        let mut sql = Sql::starting(Kind::Read, entity, filter.reaches, "SELECT ");
        reading(entity, filter.read_by(entity), &mut sql);
        sql.answers(SqlType::BigInt);
        sql.push(", nestrs_met.nestrs_place FROM ");
        let places = Some(places(rows.len()));
        let list = |(at, column): (usize, &ColumnName)| {
            let held = rows.iter().map(|given| given[at].clone()).collect();
            Value::List(&entity.columns[entity.place(*column)].sql, held)
        };
        let lists = key.iter().enumerate().map(list).collect();
        let names = (0..key.len()).map(|at| ("nestrs_k", at)).collect();
        sourced(" AS nestrs_met", places, lists, names, &mut sql);
        sql.push(" JOIN ");
        sql.push(&texts.table);
        sql.push(" AS ");
        sql.push(ROW);
        let mut joint = " ON ";
        for (at, column) in key.iter().enumerate() {
            sql.push(joint);
            sql.column(*column);
            sql.push(operator!("="));
            sql.numbered("nestrs_met.nestrs_k", at);
            joint = " AND ";
        }
        held(entity, filter, Vec::new(), " WHERE ", &mut sql);
        sql.ended("SELECT")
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
        let mut sql = Sql::starting(Kind::Write, entity, filter.reaches, &texts(entity).update);
        sets(entity, changes, &mut sql);
        let joint = asking(&references, " WHERE ", &mut sql);
        held(entity, &filter, asked.conditions, joint, &mut sql);
        sql.points(references);
        answering(entity, "", filter, "UPDATE", sql)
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
        let mut sql = Sql::starting(Kind::Write, entity, filter.reaches, "");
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
        sql.ended("UPDATE")
    }

    /// The one erasing the rows of `entity` that `filter` reaches and `asked` asks for: the foreign
    /// keys of the tables pointing to it say what becomes of theirs.
    pub fn delete(entity: &'static EntityInfo, filter: RowFilter, asked: Criteria) -> Self {
        let mut sql = Sql::starting(Kind::Write, entity, filter.reaches, "");
        let lock = asked.is_ordered().then_some(LOCKED);
        let apart = found(entity, filter, asked, &[], lock, false, &mut sql);
        sql.push(&texts(entity).delete);
        kept_to(entity, apart, &[], " USING", &mut sql);
        sql.ended("DELETE")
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
        let mut sql = Sql::starting(Kind::Write, entity, filter.reaches, "");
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
        sql.ended("UPDATE")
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
        let mut sql = Sql::starting(Kind::Write, entity, filter.reaches, "");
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
        let mut sql = Sql::starting(Kind::Write, entity, LIVE_ALONE, "");
        given_back(entity, at, &mut sql);
        let key = &entity.columns[relation.key];
        sql.push(" FROM ");
        let undone = [
            Value::List(&key.sql, keys),
            Value::List(&SqlType::Timestamp, since),
        ];
        unnested(undone, &mut sql);
        sql.push(" AS nestrs_undone (nestrs_key, nestrs_since) WHERE ");
        sql.column(key.name);
        sql.push(concat!(operator!("="), "nestrs_undone.nestrs_key"));
        if let Some(deleted) = entity.deleted_at {
            sql.push(" AND ");
            sql.column(entity.columns[deleted].name);
            sql.push(concat!(operator!("="), "nestrs_undone.nestrs_since"));
        }
        restored(entity, pointed, sql)
    }

    /// The one deleting again the live rows of `entity`, their key one of `keys`, that point by the
    /// relation of `over` to a deleted one: since that one was, so that they come back with it.
    pub fn held_back(entity: &'static EntityInfo, keys: &[Vec<Value>], over: Over) -> Self {
        let ((from, relation), deleted) = over;
        let target = (relation.target)();
        let mut sql = Sql::starting(Kind::Write, entity, LIVE_ALONE, &texts(entity).update);
        if let Some(deleted) = entity.deleted_at {
            sql.name(entity.columns[deleted].name);
        }
        sql.push(" = nestrs_over.nestrs_since FROM (SELECT ");
        sql.name(relation.found_by().name);
        sql.push(", ");
        sql.name(deleted);
        sql.push(" FROM ");
        sql.table(&texts(target).table);
        sql.push(") AS nestrs_over (nestrs_key, nestrs_since) WHERE nestrs_over.nestrs_since IS NOT NULL AND ");
        sql.column(from.columns[relation.key].name);
        sql.push(concat!(operator!("="), "nestrs_over.nestrs_key"));
        one_of(entity, &RowFilter::unscoped(), keys, " AND ", &mut sql);
        sql.ended("UPDATE")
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
    keyed(entity, " RETURNING ", &mut sql);
    if let Some(deleted) = entity.deleted_at {
        sql.push(", ");
        sql.off(Row::Old, |sql| answer(&entity.columns[deleted], sql));
    }
    for (column, _) in pointed {
        sql.push(", ");
        answer(column, &mut sql);
    }
    sql.ended("UPDATE")
}

/// Write the key of a row of `entity`, `joint` standing before it, which each row it answers then holds.
fn keyed(entity: &'static EntityInfo, mut joint: &'static str, sql: &mut Sql) {
    for place in entity.key {
        sql.push(joint);
        answer(&entity.columns[*place], sql);
        joint = ", ";
    }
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
            sql.finds(|sql| held(entity, &filter, conditions, joint, sql));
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
        sql.push("WITH nestrs_met (");
        sql.push(&texts.met_key);
        sql.push(") AS MATERIALIZED (SELECT ");
        sql.push(&texts.key);
        sql.push(&texts.from);
        let next = asking(references, " WHERE ", sql);
        sql.finds(|sql| {
            held(entity, &filter, conditions, next, sql);
            ordered(entity, &filter, asked, sql);
        });
        sql.push(lock);
        sql.push(")");
        joint = ", ";
    } else {
        apart = Some((filter, conditions));
    }
    if tallied {
        sql.push(joint);
        sql.push("nestrs_left (nestrs_kept) AS (");
    } else if apart.is_none() {
        sql.push(" ");
    }
    apart
}

/// Answer how many rows were written, and how many of them are not kept.
fn tally(sql: &mut Sql) {
    sql.push(") SELECT pg_catalog.count(*), pg_catalog.count(*) FILTER (WHERE NOT nestrs_kept)");
    sql.push(" FROM nestrs_left");
    sql.tallied();
    sql.answers(SqlType::BigInt);
    sql.answers(SqlType::BigInt);
}

/// Write whether a row meets `left`, an unknown being a no.
fn judged(left: ErasedCondition, sql: &mut Sql) {
    sql.push("(");
    sql.ruled(|sql| left.0.write(sql));
    sql.push(") IS TRUE");
}

/// The write `sql` is, held to `filter`, answering each row it wrote as the database keeps it, then its
/// `place` where that is written, then whether its caller may leave it so, where that asks something
/// of it.
fn answering(
    entity: &'static EntityInfo,
    place: &'static str,
    filter: RowFilter,
    operation: &'static str,
    mut sql: Sql,
) -> Statement {
    sql.push(" RETURNING ");
    reading(entity, filter.answered_to(entity), &mut sql);
    let left = filter.split().1;
    if !place.is_empty() {
        sql.answers(SqlType::BigInt);
        sql.push(place);
    }
    if !left.is_always() {
        sql.answers(SqlType::Bool);
        sql.push(", ");
        judged(left, &mut sql);
    }
    sql.ended(operation)
}

const NO_KEY: &str = "a row is met by the entity's key, a `unique` column or the columns of a \
                      `unique(...)` list, and this names none of them";

const NOT_GIVEN: &str = "a row is met by what the insert gives here, and it leaves it to the \
                         database: give it with `.set`, or name a key `New…` gives";

const NULL: &str = "a null meets no row, so each call would insert one more: give it, or insert \
                    it alone";

pub(crate) const DELETED: &str = "a row is met among the live ones, and this one is inserted deleted: \
                       insert it alone";

/// The insert of `row`, a column it does not set being the database's to give, up to what it
/// does where a live row holds what it gives `key`, if any is named. It inserts nothing where one of
/// `references` points to no row it may.
fn inserting(
    entity: &'static EntityInfo,
    mut row: Changeset,
    key: &[ColumnName],
    references: Vec<Reference>,
    reaches: Reaches,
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
    let mut sql = Sql::starting(Kind::Write, entity, reaches, &texts.insert);
    into(entity, &given, &mut sql);
    // A row of `VALUES` takes no condition.
    let mut joint = match references.is_empty() {
        true => " VALUES (",
        false => " SELECT ",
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
        meeting(entity, key, &mut sql);
    }
    sql
}

/// Write that a row an insert gives meets the live one holding what it gives `key`.
fn meeting(entity: &'static EntityInfo, key: &[ColumnName], sql: &mut Sql) {
    let mut joint = " ON CONFLICT (";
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
    held(entity, &RowFilter::unscoped(), Vec::new(), " WHERE ", sql);
}

/// The keys that `rows` give, each to be held to what `filter` asks of the row it points to.
fn references<'r>(
    entity: &'static EntityInfo,
    filter: &'r RowFilter,
    rows: &'r [&Changeset],
) -> impl Iterator<Item = Reference> + 'r {
    let of = move |row: &&Changeset| Reference::all(entity, filter, row, None);
    rows.iter().flat_map(of)
}

/// The insert of `rows`, each plain, setting the same columns and giving `key` a value, up to what one
/// does where a live row holds it. It inserts none where one of `references` points to no row it may.
fn inserting_many(
    entity: &'static EntityInfo,
    rows: &[&Changeset],
    key: &[ColumnName],
    references: Vec<(Reference, Vec<Value>)>,
    reaches: Reaches,
) -> Sql {
    let mut sql = Sql::starting(Kind::Write, entity, reaches, &texts(entity).insert);
    let Lists {
        held,
        names,
        columns,
    } = listed(entity, rows);
    into(entity, &columns, &mut sql);
    sql.push(" SELECT ");
    given_by_lists(entity, columns, &mut sql);
    sql.push(" FROM ");
    sourced(NEW, None, held, names, &mut sql);
    asking_each(references, " WHERE ", &mut sql);
    meeting(entity, key, &mut sql);
    sql
}

/// The upsert `sql` is, up to what it does where a live row holds its key: that one becomes what
/// `changes` says, where `met` reaches it, `said` being the fields its caller gives the insert. It
/// answers each row as [`Statement::insert_or_update`] says.
fn updating(
    entity: &'static EntityInfo,
    said: Vec<&'static str>,
    filter: RowFilter,
    met: RowFilter,
    changes: Changeset,
    mut sql: Sql,
) -> Statement {
    let texts = texts(entity);
    let mut unsaid = Vec::from_iter(entity.columns);
    unsaid.retain(|column| column.nullable && !said.contains(&column.field));
    sql.gives(unsaid);
    sql.push(" DO UPDATE SET ");
    sets(entity, changes, &mut sql);
    // Of the live ones, though its index holds no other: one of every row may stand beside it.
    let (met, updated) = met.split();
    held(entity, &met, Vec::new(), " WHERE ", &mut sql);
    sql.push(" RETURNING ");
    reading(entity, filter.answered_to(entity), &mut sql);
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
    sql.ended("INSERT")
}

/// Write the names of the columns `given` stands beside, by their places.
fn into<T>(entity: &EntityInfo, given: &[(usize, T)], sql: &mut Sql) {
    let mut joint = " (";
    for (place, _) in given {
        sql.push(joint);
        sql.name(entity.columns[*place].name);
        joint = ", ";
    }
    if !given.is_empty() {
        sql.push(")");
    }
}

/// What the rows a call gives are read from.
const NEW: &str = " AS nestrs_new";

/// Rows, each plain and setting the same columns, a list for each column.
struct Lists {
    held: Vec<Value>,
    /// What `nestrs_new` calls each of them: a word, and the place of its column.
    names: Vec<(&'static str, usize)>,
    /// The places of these columns, each beside the items of all its arrays where it holds one, a row
    /// saying where its own start and end: an array of arrays has as many in each.
    columns: Vec<(usize, Option<Value>)>,
}

fn listed(entity: &'static EntityInfo, rows: &[&Changeset]) -> Lists {
    let mut given = Changeset::by_column(rows);
    let (mut lists, mut names, mut columns) = (Vec::new(), Vec::new(), Vec::new());
    for (place, column) in entity.columns.iter().enumerate() {
        let held = given.iter().position(|(name, _)| *name == column.name);
        let Some((_, held)) = held.map(|at| given.swap_remove(at)) else {
            continue;
        };
        let items = match column.sql {
            SqlType::Array(item) => {
                let (items, first, last) = flat(held);
                for (name, bounds) in [("nestrs_f", first), ("nestrs_l", last)] {
                    names.push((name, place));
                    lists.push(Value::List(&SqlType::Int, bounds));
                }
                Some(Value::List(as_bound(item), items))
            }
            _ => {
                names.push(("nestrs_c", place));
                lists.push(Value::List(&column.sql, held));
                None
            }
        };
        columns.push((place, items));
    }
    Lists {
        held: lists,
        names,
        columns,
    }
}

/// The places of `count` rows, a list of them.
fn places(count: usize) -> Value {
    let places = (0..).take(count).map(Value::BigInt);
    Value::List(&SqlType::BigInt, places.collect())
}

/// Write `lists` as the rows `source` is of, `placed` being a list of their places where these are
/// asked for, which it calls `place`.
fn sourced(
    source: &'static str,
    placed: Option<Value>,
    lists: Vec<Value>,
    names: Vec<(&'static str, usize)>,
    sql: &mut Sql,
) {
    let mut joint = " (";
    let place = placed.is_some();
    unnested(placed.into_iter().chain(lists), sql);
    sql.push(source);
    if place {
        sql.push(" (nestrs_place");
        joint = ", ";
    }
    for (name, place) in names {
        sql.push(joint);
        sql.numbered(name, place);
        joint = ", ";
    }
    sql.push(")");
}

/// The items of all of `arrays`, then where the first and the last of each stands among them, counted
/// from 1: nulls where it is one, and a first past the last where it holds none.
fn flat(arrays: Vec<Value>) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let (mut items, mut first, mut last) = (Vec::new(), Vec::new(), Vec::new());
    // A message holds fewer of them than an `integer` counts.
    let bound = |at: usize| i32::try_from(at).map_or(Value::Null(SqlType::Int), Value::Int);
    for array in arrays {
        if let Value::List(_, mut held) = array {
            first.push(bound(items.len() + 1));
            items.append(&mut held);
            last.push(bound(items.len()));
        } else {
            first.push(Value::Null(SqlType::Int));
            last.push(Value::Null(SqlType::Int));
        }
    }
    (items, first, last)
}

/// Write what the row `nestrs_new` gives each of `lists`, the columns [`listed`] answers. An array of labels
/// is cast once it is cut: a cast of all of them would be made anew for each row.
fn given_by_lists(entity: &EntityInfo, lists: Vec<(usize, Option<Value>)>, sql: &mut Sql) {
    let mut joint = "";
    for (place, items) in lists {
        sql.push(joint);
        sql.writes(Some(place));
        match items {
            None => sql.numbered("nestrs_new.nestrs_c", place),
            Some(items) => {
                sql.push("(");
                sql.bind(items);
                sql.numbered(")[nestrs_new.nestrs_f", place);
                sql.numbered(":nestrs_new.nestrs_l", place);
                sql.push("]");
                let array = entity.columns[place].sql;
                if !array.cast().is_empty() {
                    sql.cast(array);
                }
            }
        }
        joint = ", ";
    }
    sql.writes(None);
}

/// The type a value of `item` is bound in, before any cast.
fn as_bound(item: &'static SqlType) -> &'static SqlType {
    match item {
        SqlType::Enum(..) => &SqlType::Text,
        item => item,
    }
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
