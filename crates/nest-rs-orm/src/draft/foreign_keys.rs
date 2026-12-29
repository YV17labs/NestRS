//! A foreign key, and the relation that says it.

use nest_rs_database::__private::{EntityInfo, RelationInfo};

use super::columns::{name, named};
use super::names::{Name, Suffix, derived, free, is_given};
use super::piece::Piece;
use super::rehearsal::Reading;

/// `REFERENCES org (id) ON DELETE RESTRICT`.
fn references(reading: &Reading, by: &RelationInfo) -> String {
    let target = (by.target)();
    let names = reading.names();
    let table = reading.standing.table_of(&target.table.to_string());
    format!(
        "REFERENCES {} ({}) ON DELETE {}",
        names.relation(&table),
        names.one(&name(target, target.key[0])),
        by.on_delete.to_string().to_uppercase()
    )
}

/// What a column of `table`, being made, says of the row it points to.
pub(super) fn inline(
    reading: &Reading,
    table: &Name,
    from: &EntityInfo,
    by: &RelationInfo,
) -> String {
    let columns = named(from, &[by.key]);
    let named = match is_given(&table.name, &columns, Suffix::ForeignKey) {
        true => String::new(),
        false => {
            let named = derived(&table.name, &columns, Suffix::ForeignKey);
            format!(" CONSTRAINT {}", reading.names().one(&named))
        }
    };
    format!("{named} {}", references(reading, by))
}

/// Whether what `by` points to stands, found by a whole unique index of its key: Postgres takes no
/// foreign key to anything else.
pub(super) fn may_point(reading: &Reading, by: &RelationInfo) -> bool {
    let target = (by.target)();
    let key = [Some(name(target, target.key[0]))];
    let table = reading.standing.table_of(&target.table.to_string());
    let shape = reading.shape(&table);
    shape.is_some_and(|shape| {
        let mut indexes = shape.indexes.iter();
        indexes.any(|index| index.unique && index.live.is_none() && index.columns == key)
    })
}

/// The foreign key `by` says, on `table`, which this draft made: it is empty.
pub(super) fn close(
    reading: &Reading,
    table: &Name,
    from: &EntityInfo,
    by: &RelationInfo,
) -> Piece {
    let columns = named(from, &[by.key]);
    let names = reading.names();
    let named = free(
        &derived(&table.name, &columns, Suffix::ForeignKey),
        |name| {
            let standing = reading.standing.table(table);
            standing.is_some_and(|table| table.constraints.contains(name))
        },
    );
    let (of, constraint) = (names.relation(table), names.one(&named));
    let (list, to) = (names.list(&columns), references(reading, by));
    Piece::shared(
        format!("add_{named}"),
        vec![format!(
            "ALTER TABLE {of} ADD CONSTRAINT {constraint} FOREIGN KEY ({list}) {to};"
        )],
        vec![format!("ALTER TABLE {of} DROP CONSTRAINT {constraint};")],
    )
}
