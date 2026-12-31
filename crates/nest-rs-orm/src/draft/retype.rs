//! [`retype`] — a column made the type its field reads, in parts: what changes with it on its table
//! is said in the same statement, for each one writes every row again.

use nest_rs_database::__private::{EntityInfo, SqlType};

use super::cast::{Cast, Typed};
use super::columns::{altered, literal, name, size, written_type};
use super::names::Name;
use super::notes::{commented, fails, note, reads, rewrites};
use super::piece::{Piece, Undone};
use super::rehearsal::Reading;
use super::standing::{StandingColumn, StandingIndex};

/// One column that changes type.
pub(super) struct Retype {
    pub(super) table: Name,
    pub(super) column: String,
    /// What its line says.
    pub(super) words: String,
    up: Way,
    /// What stands in for one the developer is to correct, on the scratch database.
    stands_in: Option<Way>,
    /// `Err` says why nothing undoes it.
    down: Result<Way, String>,
}

/// What one way of it says: notes, then statements of their own, then its clauses of the one
/// `ALTER TABLE`, then what follows.
#[derive(Default)]
struct Way {
    notes: Vec<String>,
    before: Vec<String>,
    clauses: Vec<String>,
    after: Vec<String>,
}

/// The column of `entity` at `place`, made the type and the size its field says.
pub(super) fn retype(reading: &Reading, table: &Name, entity: &EntityInfo, place: usize) -> Retype {
    let names = reading.names();
    let (of, column) = (names.relation(table), name(entity, place));
    let written = names.one(&column);
    let sql = entity.columns[place].sql;
    let word = sql.to_string();
    let said = (&*word, size(reading, entity, place));
    let to = written_type(reading, entity, place);
    let standing = reading.standing.column(table, &column);
    let shape = reading.column_shape(table, &column);
    let held = shape.map_or(said, |held| (&*held.sql[0], held.size));
    let read = shape.is_some_and(|held| held.sql.contains(&word));
    let from = standing.map_or(held.0, |column| &column.sql);
    let default = standing.and_then(|column| column.default.as_deref());
    // What the database computes is cast by itself alone, then computed again: nothing of it is lost.
    let computed = standing.and_then(|column| column.computed.as_ref());
    let between = |from, to| match Cast::between(from, to) {
        Cast::Loses(_) if computed.is_some() => Cast::Fails,
        does => does,
    };
    let using = |from, to, by: &str| match computed {
        None => Cast::using(&written, from, to, by),
        Some(_) => String::new(),
    };
    let again = |from, to| {
        let by = computed.filter(|_| is_rewritten(standing, from, to));
        by.map(|by| format!("ALTER TABLE {of} ALTER COLUMN {written} SET EXPRESSION AS ({by});"))
    };
    let does = between(held, said);
    let by_using = using(held.0, said.0, &to);
    // Postgres casts a default as it does a value, by itself or not at all.
    let by_itself = by_using.is_empty() && !matches!(does, Cast::Loses(_));
    let renewed = default.filter(|_| !by_itself || Cast::renews_a_default(held.0, said.0));
    let changed = |to: &str, using: &str, default: Option<&str>| {
        let mut clauses = vec![format!("ALTER COLUMN {written} TYPE {to}{using}")];
        if renewed.is_some() {
            clauses.insert(0, format!("ALTER COLUMN {written} DROP DEFAULT"));
        }
        if let Some(default) = default {
            clauses.push(format!("ALTER COLUMN {written} SET DEFAULT {default}"));
        }
        clauses
    };
    let own = entity.constant(place);
    let set = renewed.and_then(|default| match (&own, does) {
        (Some(own), _) => Some(own.as_str()),
        (None, Cast::Loses(_)) => None,
        _ => Some(literal(default)),
    });
    let integer = matches!(sql, SqlType::SmallInt | SqlType::Int | SqlType::BigInt);
    let sequence = standing.and_then(|column| column.sequence.as_ref());
    let sequence = sequence.filter(|_| integer);
    let counted = |to: &str| {
        let counted = sequence.map(|(name, _)| format!("ALTER SEQUENCE {name} AS {to};"));
        counted.into_iter().collect::<Vec<_>>()
    };
    let numbered = standing.is_some_and(|column| column.identity) && !integer;
    let indexes = reading.standing.table(table).into_iter();
    let indexes = indexes.flat_map(|table| &table.indexes);
    let at = At {
        of: &of,
        column: &column,
        standing,
        indexes: indexes
            .filter(|index| index.columns.contains(&column))
            .collect(),
    };
    let mut up = Way::default();
    if numbered {
        up.before.push(format!(
            "ALTER TABLE {of} ALTER COLUMN {written} DROP IDENTITY;"
        ));
    }
    let mut stands_in = None;
    let mut words = match does {
        Cast::Loses(why) => {
            let how = Cast::to_correct(&written, held.0, sql, &to);
            let lost = renewed.filter(|_| own.is_none()).map(literal);
            let lost = lost.map(|default| format!(". Its default was {default}: say it again"));
            up.notes.push(note(&format!(
                "to write: how each {from} becomes {to}. By itself, {why}{}",
                lost.unwrap_or_default()
            )));
            stands_in = Some(Way {
                before: up.before.clone(),
                clauses: changed(&to, &format!(" USING NULL::{to}"), set),
                ..Way::default()
            });
            up.clauses = changed(&to, &how, set);
            format!("to write: by itself, {why}")
        }
        _ => {
            up.clauses = changed(&to, &by_using, set);
            up.after = counted(&to);
            up.after.extend(again(held, said));
            match does {
                Cast::Fails => format!("made {to}, where every value fits"),
                Cast::Loosens(why) => format!("made {to}: {why}"),
                _ => format!("made {to}"),
            }
        }
    };
    let released = match said.1 {
        _ if !read => Some(format!(
            "a release still running that reads {}.{column} as {from} fails from the moment this is \
             applied",
            names.said(table)
        )),
        Some(size) if size.rounds(held.1) && computed.is_none() => Some(format!(
            "a release still running has what it writes to {}.{column} past those places rounded, \
             in silence",
            names.said(table)
        )),
        _ => None,
    };
    let rewritten = is_rewritten(standing, held, said);
    up.notes.extend(at.told(held, said, does, rewritten));
    up.notes.extend(released.map(|released| note(&released)));
    if standing.is_some_and(|column| column.domain) {
        up.notes
            .push(note("the checks and the default of its domain leave it"));
    }
    if numbered {
        up.notes.push(note(&format!(
            "an identity takes integers alone: {column} is one no more, and each insert says it"
        )));
        words.push_str(". It is an identity no more, which takes integers alone");
    }
    let bounded = held.1.is_none() && standing.is_some_and(|held| held.length().is_some());
    let back = match between(said, held) {
        // By what the boot has no word for.
        Cast::Keeps if bounded => Cast::Fails,
        back => back,
    };
    let down = match back {
        Cast::Loses(why) => Err(format!("from {to} to {from}, {why}")),
        _ => {
            let was = sequence.filter(|_| !matches!(does, Cast::Loses(_)));
            // Its domain takes each value back, and is asked of each.
            let checked = standing.is_some_and(|column| column.domain_checked);
            let rewritten = checked || is_rewritten(standing, said, held);
            let mut notes = at.told(said, held, back, rewritten);
            if checked {
                notes.push(fails("a value does not pass the checks of its domain"));
            }
            Ok(Way {
                notes,
                before: was.map_or_else(Vec::new, |(_, was)| counted(was)),
                clauses: changed(from, &using(said.0, held.0, from), renewed.map(literal)),
                after: again(said, held).into_iter().collect(),
            })
        }
    };
    Retype {
        table: table.clone(),
        column,
        words,
        up,
        stands_in,
        down,
    }
}

/// Where a type changes: the `column` of the table `of`, and the indexes that hold it.
struct At<'a> {
    of: &'a str,
    column: &'a str,
    standing: Option<&'a StandingColumn>,
    indexes: Vec<&'a StandingIndex>,
}

impl At<'_> {
    /// What a statement that makes each value of `from` one of `to` says: how long it holds the
    /// table, what stops it, and what it cuts.
    fn told(&self, from: Typed<'_>, to: Typed<'_>, does: Cast, is_rewritten: bool) -> Vec<String> {
        let Self { of, column, .. } = self;
        let checked = self.standing.is_some_and(|column| column.checked);
        let holds = match is_rewritten {
            true => Some(rewrites(of)),
            false => checked.then(|| reads(of)),
        };
        // Two texts equal in one type are not in the other, and an index is of one alone.
        let loosens = |from, to| matches!(Cast::between(from, to), Cast::Loosens(_));
        let is_folded = loosens(to, from);
        let otherwise = is_folded || loosens(from, to);
        let built = !is_rewritten && otherwise && !self.indexes.is_empty();
        let built = built.then(|| {
            note(&format!(
                "builds each index on {column} again, and no one reads nor writes {of} meanwhile"
            ))
        });
        let refused = does.may_fail(from, to);
        let refused = refused.then(|| fails("a value does not fit"));
        let mut indexes = self.indexes.iter();
        let equal = is_folded && indexes.any(|index| index.unique);
        let equal = equal.then(|| {
            let two = format!("a unique index on {column} finds two rows equal again");
            fails(&two)
        });
        let cut = Cast::cuts(from, to);
        let cut = cut.then(|| note("the spaces a text ends with, past its length, are cut"));
        let told = [holds, built, refused, equal, cut];
        told.into_iter().flatten().collect()
    }
}

fn is_rewritten(column: Option<&StandingColumn>, from: Typed<'_>, to: Typed<'_>) -> bool {
    column.is_none_or(|column| column.stored) && Cast::rewrites(from, to)
}

/// The one file of `changes`, a statement for each table; `None` where there is no change.
pub(super) fn whole(reading: &Reading, changes: &[Retype]) -> Option<Piece> {
    let first = changes.first()?;
    let mut tables: Vec<(&Name, Vec<&Retype>)> = Vec::new();
    for change in changes {
        match tables.iter_mut().find(|(table, _)| *table == &change.table) {
            Some((_, on)) => on.push(change),
            None => tables.push((&change.table, vec![change])),
        }
    }
    let names = reading.names();
    let up = tables.iter().flat_map(|(table, on)| {
        let ways = on.iter().map(|change| &change.up);
        let mut lines = said(&names.relation(table), ways);
        // One the developer is to correct holds back the others of its statement.
        if on.iter().any(|change| change.stands_in.is_some()) {
            let statements = lines.iter_mut().filter(|line| !line.starts_with("--"));
            statements.for_each(|line| *line = commented(line));
        }
        lines
    });
    let stands_in = changes.iter().any(|change| change.stands_in.is_some());
    let rehearsed = stands_in.then(|| {
        let lines = tables.iter().flat_map(|(table, on)| {
            let ways = on.iter();
            let ways = ways.map(|change| change.stands_in.as_ref().unwrap_or(&change.up));
            said(&names.relation(table), ways)
        });
        lines.collect()
    });
    let never = changes
        .iter()
        .filter_map(|change| change.down.as_ref().err());
    let never: Vec<_> = never.map(String::as_str).collect();
    let undone = match never[..] {
        [] => {
            let lines = tables.iter().rev().flat_map(|(table, on)| {
                let downs = on.iter().filter_map(|change| change.down.as_ref().ok());
                said(&names.relation(table), downs)
            });
            Undone::By(lines.collect())
        }
        _ => Undone::Never(never.join("; ")),
    };
    let name = format!("change_{}_{}", first.table.name, first.column);
    Some(Piece {
        rehearsed,
        ..Piece::alone(name, up.collect(), undone)
    })
}

/// The lines of `ways`, each of the table `of`, in one statement.
fn said<'a>(of: &str, ways: impl Iterator<Item = &'a Way>) -> Vec<String> {
    let mut one = Way::default();
    for way in ways {
        let notes = way.notes.iter();
        for note in notes {
            if !one.notes.contains(note) {
                one.notes.push(note.clone());
            }
        }
        one.before.extend_from_slice(&way.before);
        one.clauses.extend_from_slice(&way.clauses);
        one.after.extend_from_slice(&way.after);
    }
    let made = altered(of, &one.clauses);
    [one.notes, one.before, vec![made], one.after].concat()
}
