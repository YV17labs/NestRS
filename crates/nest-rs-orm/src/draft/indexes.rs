//! An index, as its statement makes it.

use nest_rs_database::__private::IndexShape;

use super::columns::reads;
use super::names::{Name, Suffix, derived, free};
use super::piece::{Piece, Place, note};
use super::rehearsal::Reading;
use super::standing::StandingIndex;

/// What the draft names `index`, one of `table`'s.
fn named(reading: &Reading, table: &Name, index: &IndexShape) -> Name {
    let columns: Vec<_> = index.columns.iter().flatten().cloned().collect();
    let suffix = match (index.unique, &index.live) {
        (true, Some(_)) => Suffix::UniqueLive,
        (true, None) => Suffix::Unique,
        _ => Suffix::Index,
    };
    let taken = |name: &str| reading.standing.taken.contains(&table.beside(name));
    table.beside(&free(&derived(&table.name, &columns, suffix), taken))
}

/// The statement making `index` on `table`, and its name.
pub(super) fn creation(
    reading: &Reading,
    table: &Name,
    index: &IndexShape,
    concurrently: bool,
) -> (String, Name) {
    let (names, named) = (reading.names(), named(reading, table, index));
    let columns: Vec<_> = index.columns.iter().flatten().cloned().collect();
    let live = index.live.as_ref();
    let live = live.map(|column| format!(" WHERE {} IS NULL", names.one(column)));
    let made = format!(
        "CREATE {}INDEX {}{} ON {} ({}){};",
        if index.unique { "UNIQUE " } else { "" },
        if concurrently { "CONCURRENTLY " } else { "" },
        names.one(&named.name),
        names.relation(table),
        names.list(&columns),
        live.unwrap_or_default()
    );
    (made, named)
}

/// `index`, on `table`, which stood: built while the app goes on.
pub(super) fn build(reading: &Reading, table: &Name, index: &IndexShape) -> Piece {
    let (made, named) = creation(reading, table, index, true);
    let columns: Vec<_> = index.columns.iter().flatten().map(String::as_str).collect();
    let fails = index.unique.then(|| {
        let columns = columns.join(", ");
        note(&format!(
            "fails while two rows that stand hold the same {columns}"
        ))
    });
    let gone = reading.names().relation(&named);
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
