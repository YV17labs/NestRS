//! [`joined`] — the columns foreign keys join. One changes type with the others: Postgres compares
//! them, and reads each table whole for a key that stands meanwhile.

use std::collections::BTreeSet;

use nest_rs_database::__private::EntityInfo;

use super::columns::{name, retype};
use super::foreign_keys::checked;
use super::names::Name;
use super::notes::{note, reads};
use super::piece::{Piece, Undone};
use super::rehearsal::Reading;
use super::standing::StandingKey;

/// A column, by its table.
pub(super) type Of = (Name, String);

/// The columns reached from one by the keys that join them.
pub(super) struct Joined<'a> {
    pub(super) columns: Vec<Of>,
    /// Each key, by the table it is of.
    pub(super) keys: Vec<(&'a Name, &'a StandingKey)>,
}

/// What the foreign keys join to `column`, itself first.
pub(super) fn joined(reading: &Reading, column: Of) -> Joined<'_> {
    let tables = &reading.standing.tables;
    let mut found = Joined {
        columns: vec![column],
        keys: Vec::new(),
    };
    loop {
        let keys = tables.iter().flat_map(|table| {
            let keys = table.foreign_keys.iter();
            keys.map(|key| (&table.name, key))
        });
        let met = keys.filter(|(of, key)| {
            let mut met = found.keys.iter();
            !met.any(|(on, one)| on == of && one.name == key.name)
        });
        let next = met.map(|(of, key)| {
            let pairs = key.columns.iter().zip(&key.targets);
            let pairs = pairs.map(|(from, to)| [(of.clone(), from), (key.to.clone(), to)]);
            let pairs = pairs.map(|pair| pair.map(|(of, column)| (of, column.clone())));
            let ours = |pair: &[Of; 2]| pair.iter().any(|one| found.columns.contains(one));
            ((of, key), pairs.filter(ours).flatten().collect::<Vec<_>>())
        });
        let Some((key, columns)) = next.into_iter().find(|(_, columns)| !columns.is_empty()) else {
            return found;
        };
        found.keys.push(key);
        for column in columns {
            if !found.columns.contains(&column) {
                found.columns.push(column);
            }
        }
    }
}

/// A column of `entity` at `place`, of the type `held` says.
pub(super) struct Retyped<'a> {
    pub(super) entity: &'static EntityInfo,
    pub(super) place: usize,
    pub(super) held: &'a str,
}

/// Each of `columns` made the type its field reads, in one statement each and one file, the `keys`
/// that join them dropped before and added back after; then each key held to the rows that stand,
/// which the app reads and writes meanwhile. And what the line of the first says.
pub(super) fn change(
    reading: &Reading,
    keys: &[(&Name, &StandingKey)],
    columns: &[Retyped<'_>],
) -> (Vec<Piece>, String) {
    let names = reading.names();
    let changes = columns.iter().map(|one| {
        let table = reading.table_of(one.entity);
        let column = format!("{}.{}", names.said(&table), name(one.entity, one.place));
        (
            column,
            retype(reading, &table, one.entity, one.place, one.held),
        )
    });
    let mut changes = changes.collect::<Vec<_>>().into_iter();
    let Some((_, (mut whole, mut words))) = changes.next() else {
        return (Vec::new(), String::new());
    };
    let first = words.clone();
    for (column, (piece, does)) in changes {
        words.push_str(&match does == first {
            true => format!(", and {column} with it"),
            false => format!("; {column} {does}"),
        });
        whole = with(whole, piece);
    }
    if keys.is_empty() {
        return (vec![whole], words);
    }
    let held: BTreeSet<_> = keys.iter().flat_map(|(of, key)| [*of, &key.to]).collect();
    let held: Vec<_> = held
        .into_iter()
        .map(|table| names.relation(table))
        .collect();
    let holds = note(&format!(
        "no one reads nor writes {} while this is applied: each key that joins them is dropped, \
         and added back",
        held.join(", ")
    ));
    let alter = |(of, key): &(&Name, &StandingKey)| {
        let (of, name) = (names.relation(of), names.one(&key.name));
        (format!("ALTER TABLE {of}"), name)
    };
    let dropped = keys.iter().map(|key| {
        let (of, name) = alter(key);
        format!("{of} DROP CONSTRAINT {name};")
    });
    let dropped: Vec<_> = dropped.collect();
    let added = |end: &str| {
        let keys = keys.iter().map(|key| {
            let (of, name) = alter(key);
            let whole = key.1.definition.trim_end_matches(" NOT VALID");
            let end = if whole == key.1.definition {
                end
            } else {
                " NOT VALID"
            };
            format!("{of} ADD CONSTRAINT {name} {whole}{end};")
        });
        keys.collect::<Vec<_>>()
    };
    let around = |lines: Vec<String>, end| [dropped.clone(), lines, added(end)].concat();
    whole.rehearsed = whole.rehearsed.map(|lines| around(lines, " NOT VALID"));
    whole.up = [vec![holds.clone()], around(whole.up, " NOT VALID")].concat();
    if let Undone::By(down) = whole.undone {
        let read: BTreeSet<_> = keys.iter().map(|(of, _)| *of).collect();
        let read = read.into_iter().map(|of| reads(&names.relation(of)));
        let read = read.collect();
        whole.undone = Undone::By([vec![holds], read, around(down, "")].concat());
    }
    let valid = keys
        .iter()
        .filter(|(_, key)| !key.definition.ends_with(" NOT VALID"));
    let checks = valid.map(|(of, key)| checked(reading, of, &key.name));
    let pieces = [whole].into_iter().chain(checks).collect();
    words.push_str("; the keys that join them are checked again by themselves");
    (pieces, words)
}

/// `one`, then `other`, as one piece: undone where each is.
fn with(one: Piece, other: Piece) -> Piece {
    let rehearsed = [&one, &other].map(Piece::plays);
    let stands_in = one.rehearsed.is_some() || other.rehearsed.is_some();
    let undone = match (one.undone, other.undone) {
        (Undone::By(one), Undone::By(other)) => Undone::By([other, one].concat()),
        (Undone::Never(one), Undone::Never(other)) => Undone::Never(format!("{one}; {other}")),
        (Undone::Never(why), _) | (_, Undone::Never(why)) => Undone::Never(why),
    };
    Piece {
        up: [one.up, other.up].concat(),
        rehearsed: stands_in.then(|| rehearsed.into()),
        undone,
        ..one
    }
}
