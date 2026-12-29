//! An index, as its statement makes it.

use nest_rs_database::__private::IndexShape;

use super::names::{Name, Suffix, derived, free};
use super::rehearsal::Reading;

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
