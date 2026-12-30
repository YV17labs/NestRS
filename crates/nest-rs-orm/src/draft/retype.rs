//! [`retype`] — a column made the type its field reads, in parts: what changes with it on its table
//! is said in the same statement, for each one writes every row again.

use nest_rs_database::__private::{EntityInfo, SqlType};

use super::cast::Cast;
use super::columns::{altered, literal, name, written_type};
use super::names::Name;
use super::notes::{commented, fails, note, rewrites};
use super::piece::{Piece, Undone};
use super::rehearsal::Reading;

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

/// The column of `entity` at `place`, of the type `held` says, made the one its field reads.
pub(super) fn retype(
    reading: &Reading,
    table: &Name,
    entity: &EntityInfo,
    place: usize,
    held: &str,
) -> Retype {
    let names = reading.names();
    let (of, column) = (names.relation(table), name(entity, place));
    let written = names.one(&column);
    let (sql, said) = (
        entity.columns[place].sql,
        entity.columns[place].sql.to_string(),
    );
    let to = written_type(reading, sql);
    let standing = reading.standing.column(table, &column);
    let from = standing.map_or(held, |column| &column.sql);
    let default = standing.and_then(|column| column.default.as_deref());
    let does = Cast::between(held, &said);
    let using = Cast::using(&written, held, &said, &to);
    // Postgres casts a default as it does a value, by itself or not at all.
    let by_itself = using.is_empty() && !matches!(does, Cast::Loses(_));
    let renewed = default.filter(|_| !by_itself || Cast::renews_a_default(held, &said));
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
    let mut up = Way::default();
    if numbered {
        up.before.push(format!(
            "ALTER TABLE {of} ALTER COLUMN {written} DROP IDENTITY;"
        ));
    }
    let mut stands_in = None;
    let mut words = match does {
        Cast::Loses(why) => {
            let how = Cast::to_correct(&written, held, sql, &to);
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
            up.notes
                .extend(Cast::rewrites(held, &to).then(|| rewrites(&of)));
            up.notes.push(note(&format!(
                "a release still running that reads {}.{column} as {from} fails from the moment \
                 this is applied",
                names.said(table)
            )));
            if does == Cast::Fails {
                up.notes.push(fits());
            }
            up.clauses = changed(&to, &using, set);
            up.after = counted(&to);
            match does {
                Cast::Fails => format!("made {to}, where every value fits"),
                Cast::Loosens(why) => format!("made {to}: {why}"),
                _ => format!("made {to}"),
            }
        }
    };
    if numbered {
        up.notes.push(note(&format!(
            "an identity takes integers alone: {column} is one no more, and each insert says it"
        )));
        words.push_str(". It is an identity no more, which takes integers alone");
    }
    // One of no length takes any text.
    let bounded = from != "character varying";
    let back = Cast::between(&said, if bounded { held } else { "text" });
    let down = match back {
        Cast::Loses(why) => Err(format!("from {to} to {from}, {why}")),
        _ => {
            let using = Cast::using(&written, &said, held, from);
            let rewrites = Cast::rewrites(&said, from).then(|| rewrites(&of));
            let mut notes: Vec<_> = rewrites.into_iter().collect();
            // A length or a precision, which no entity says.
            if back == Cast::Fails || standing.is_some_and(|held| held.length().is_some()) {
                notes.push(fits());
            }
            let was = sequence.filter(|_| !matches!(does, Cast::Loses(_)));
            Ok(Way {
                notes,
                before: was.map_or_else(Vec::new, |(_, was)| counted(was)),
                clauses: changed(from, &using, renewed.map(literal)),
                after: Vec::new(),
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

fn fits() -> String {
    fails("a value does not fit")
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
