//! An index, as its statement makes it.

use nest_rs_database::__private::IndexShape;

use super::names::{Name, Suffix, derived, free};
use super::notes::{note, reads};
use super::piece::{Piece, Place};
use super::rehearsal::Reading;
use super::standing::StandingIndex;

/// What the draft names `index`, one of `table`'s, beside those it has just `named`.
pub(super) fn name(reading: &Reading, table: &Name, index: &IndexShape, named: &[Name]) -> Name {
    let columns: Vec<_> = index.columns.iter().flatten().cloned().collect();
    let suffix = Suffix::of(index.unique, index.live.is_some());
    let name = free(&derived(&table.name, &columns, suffix), |name| {
        let name = table.beside(name);
        reading.standing.taken.contains(&name) || named.contains(&name)
    });
    table.beside(&name)
}

/// The statement making `index` on `table`, called `name`.
pub(super) fn creation(
    reading: &Reading,
    table: &Name,
    index: &IndexShape,
    name: &Name,
    concurrently: bool,
) -> String {
    let names = reading.names();
    let columns: Vec<_> = index.columns.iter().flatten().cloned().collect();
    let live = index.live.as_ref();
    let live = live.map(|column| format!(" WHERE {} IS NULL", names.one(column)));
    format!(
        "CREATE {}INDEX {}{} ON {} ({}){};",
        if index.unique { "UNIQUE " } else { "" },
        if concurrently { "CONCURRENTLY " } else { "" },
        names.one(&name.name),
        names.relation(table),
        names.list(&columns),
        live.unwrap_or_default()
    )
}

/// `index`, on `table`, which stood: built while the app goes on.
pub(super) fn build(reading: &Reading, table: &Name, index: &IndexShape) -> Piece {
    let name = name(reading, table, index, &[]);
    let made = creation(reading, table, index, &name, true);
    let columns: Vec<_> = index.columns.iter().flatten().map(String::as_str).collect();
    let fails = index.unique.then(|| {
        let columns = columns.join(", ");
        note(&format!(
            "fails while two rows that stand hold the same {columns}"
        ))
    });
    let gone = reading.names().relation(&name);
    Piece {
        place: Place::Outside,
        ..Piece::shared(
            format!("index_{}_{}", table.name, columns.join("_")),
            fails.into_iter().chain([made]).collect(),
            vec![format!("DROP INDEX CONCURRENTLY {gone};")],
        )
    }
}

/// `index` of `table`, gone. In a transaction: `DROP INDEX CONCURRENTLY` that is interrupted leaves
/// an invalid one of its name, which its way down then meets for ever.
pub(super) fn drop(reading: &Reading, table: &Name, index: &StandingIndex) -> Piece {
    let names = reading.names();
    let (of, written) = (names.relation(table), names.one(&index.name));
    let (up, down) = match &index.constraint {
        Some(constraint) => (
            format!("ALTER TABLE {of} DROP CONSTRAINT {written};"),
            vec![
                reads(&of),
                format!("ALTER TABLE {of} ADD CONSTRAINT {written} {constraint};"),
            ],
        ),
        None => (
            format!("DROP INDEX {};", names.relation(&table.beside(&index.name))),
            vec![
                note(&format!("no row of {of} is written while this is built")),
                // What an index is where nothing else is said.
                format!("{};", index.definition.replacen(" USING btree (", " (", 1)),
            ],
        ),
    };
    Piece::shared(format!("drop_{}", index.name), vec![up], down)
}
