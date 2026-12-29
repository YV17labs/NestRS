//! A foreign key, and the relation that says it.

use nest_rs_database::__private::{EntityInfo, ForeignKeyShape, RelationInfo};

use super::columns::{name, named, reads_unwritten, validate};
use super::names::{Name, Suffix, derived, free, is_given};
use super::piece::Piece;
use super::rehearsal::Reading;
use super::standing::StandingKey;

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
    added(reading, table, from, by, "").0
}

/// The one `by` says, on `table`, which stood: each row written from then on is held to it, then
/// those that stand, which the second reads while the app goes on.
pub(super) fn add(
    reading: &Reading,
    table: &Name,
    from: &EntityInfo,
    by: &RelationInfo,
) -> [Piece; 2] {
    let (mut first, constraint) = added(reading, table, from, by, " NOT VALID");
    first.up.insert(0, HELD.into());
    [first, checked(reading, table, &constraint)]
}

/// The piece adding the one `by` says to `table`, `end` closing its statement, and its name.
fn added(
    reading: &Reading,
    table: &Name,
    from: &EntityInfo,
    by: &RelationInfo,
    end: &str,
) -> (Piece, String) {
    let columns = named(from, &[by.key]);
    let names = reading.names();
    let constraint = derived(&table.name, &columns, Suffix::ForeignKey);
    let constraint = free(&constraint, |name| reading.constrains(table, name));
    let (of, written) = (names.relation(table), names.one(&constraint));
    let (list, to) = (names.list(&columns), references(reading, by));
    let up = format!("ALTER TABLE {of} ADD CONSTRAINT {written} FOREIGN KEY ({list}) {to}{end};");
    let down = format!("ALTER TABLE {of} DROP CONSTRAINT {written};");
    let piece = Piece::shared(format!("add_{constraint}"), vec![up], vec![down]);
    (piece, constraint)
}

/// The rows of `table` that stand held to `constraint`.
fn checked(reading: &Reading, table: &Name, constraint: &str) -> Piece {
    let names = reading.names();
    validate(
        format!("validate_{constraint}"),
        &names.relation(table),
        &names.one(constraint),
        "-- fails, and changes nothing, while a row points at nothing",
    )
}

const HELD: &str =
    "-- a row written from the moment this is applied is refused where it points at nothing";

/// The one that points where `said` does, a delete doing `held` there, made to do what `said` says.
pub(super) fn change(
    reading: &Reading,
    table: &Name,
    said: &ForeignKeyShape,
    held: &str,
) -> Option<[Piece; 2]> {
    let mut serving = reading.shape(table)?.foreign_keys.iter();
    let one = serving.find(|key| key.serves(said) && key.on_delete == held)?;
    let one = one.name.as_ref()?;
    let standing = reading.standing.table(table)?.foreign_key(one)?;
    let names = reading.names();
    let (of, written) = (names.relation(table), names.one(one));
    let whole = standing.definition.trim_end_matches(" NOT VALID");
    let changed = on_delete(whole, &said.on_delete.to_uppercase());
    let replaced = |by: &str| {
        format!("ALTER TABLE {of} DROP CONSTRAINT {written}, ADD CONSTRAINT {written} {by};")
    };
    let first = Piece::shared(
        format!("change_{one}"),
        vec![replaced(&format!("{changed} NOT VALID"))],
        vec![reads_unwritten(&of), replaced(&standing.definition)],
    );
    Some([first, checked(reading, table, one)])
}

/// `key`, a foreign key of `table`, gone.
pub(super) fn drop(reading: &Reading, table: &Name, key: &StandingKey) -> Piece {
    let names = reading.names();
    let (of, name) = (names.relation(table), names.one(&key.name));
    Piece::shared(
        format!("drop_{}", key.name),
        vec![format!("ALTER TABLE {of} DROP CONSTRAINT {name};")],
        vec![
            reads_unwritten(&of),
            format!("ALTER TABLE {of} ADD CONSTRAINT {name} {};", key.definition),
        ],
    )
}

/// `definition`, Postgres's own words for a foreign key, where a delete does `way`.
fn on_delete(definition: &str, way: &str) -> String {
    const ENDS: [&str; 3] = [" NOT DEFERRABLE", " DEFERRABLE", " INITIALLY"];
    let end = |text: &str| {
        let ends = ENDS.iter().filter_map(|end| text.rfind(end));
        ends.min().unwrap_or(text.len())
    };
    let (before, after) = definition.split_at(end(definition));
    let before = before
        .rfind(" ON DELETE ")
        .map_or(before, |at| &before[..at]);
    format!("{before} ON DELETE {way}{after}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_delete_does_changes_and_nothing_else_of_a_key() {
        let key = "FOREIGN KEY (a) REFERENCES b(id)";
        let cases = [
            ("", ""),
            (" ON DELETE CASCADE", ""),
            (
                " ON UPDATE CASCADE ON DELETE SET NULL (a)",
                " ON UPDATE CASCADE",
            ),
            (" ON UPDATE CASCADE", " ON UPDATE CASCADE"),
        ];
        for (held, kept) in cases {
            for end in ["", " DEFERRABLE", " DEFERRABLE INITIALLY DEFERRED"] {
                assert_eq!(
                    on_delete(&format!("{key}{held}{end}"), "RESTRICT"),
                    format!("{key}{kept} ON DELETE RESTRICT{end}")
                );
            }
        }
    }
}
