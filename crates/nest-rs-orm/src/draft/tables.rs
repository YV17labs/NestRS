//! A table, as its entities say it.

use nest_rs_database::__private::{EntityInfo, RelationInfo, needed};

use super::columns::{Definition, definition, name, named};
use super::foreign_keys::{inline, may_point};
use super::indexes;
use super::names::{Name, Names, Suffix, derived, free};
use super::notes::{commented, fails, note, reads, stops};
use super::object::Object;
use super::piece::{Piece, Undone};
use super::rehearsal::Reading;
use super::renames::{follow, renamed};

/// The entity whose key is the table's: the one whose key is `id`, else the first by its name.
pub(super) fn keyed(entities: &[&'static EntityInfo]) -> &'static EntityInfo {
    let by_id = |entity: &&&'static EntityInfo| named(entity, entity.key) == ["id"];
    entities.iter().find(by_id).unwrap_or(&entities[0])
}

/// `table`, which nothing is yet, as each of its `entities` says it: the columns of the first are
/// followed by those the others alone read, and by its indexes.
pub(super) fn create(reading: &Reading, table: &Name, entities: &[&'static EntityInfo]) -> Piece {
    let names = reading.names();
    let key = named(keyed(entities), keyed(entities).key);
    let mut said: Vec<(String, Definition)> = Vec::new();
    for entity in entities {
        for place in 0..entity.columns.len() {
            let column = name(entity, place);
            if said.iter().any(|(name, _)| *name == column) {
                continue;
            }
            let alone = key == [&*column];
            let required = entities.iter().any(|entity| {
                let mut columns = entity.columns.iter();
                columns.any(|one| one.name.to_string() == column && !one.nullable)
            });
            let mut defined = definition(reading, entity, place, required && !alone);
            let mut end = String::new();
            if alone {
                end.push_str(&names.constraint(table, &[], Suffix::PrimaryKey));
                end.push_str(" PRIMARY KEY");
            }
            let mut relations = entities
                .iter()
                .flat_map(|entity| entity.relations.iter().map(move |by| (*entity, by)));
            let pointing = relations.find(|(entity, by)| name(entity, by.key) == column);
            if let Some((from, by)) = pointing
                && (may_point(reading, by) || itself(reading, table, by, &key))
            {
                end.push_str(&inline(reading, table, from, by));
            }
            defined.sql.push_str(&end);
            if let Some((_, stand_in)) = &mut defined.to_write {
                stand_in.push_str(&end);
            }
            said.push((column, defined));
        }
    }
    let closing = (key.len() > 1).then(|| {
        let named = names.constraint(table, &[], Suffix::PrimaryKey);
        format!("{named} PRIMARY KEY ({})", names.list(&key))
    });
    let table_name = names.relation(table);
    let (mut indexes, mut named) = (Vec::new(), Vec::new());
    for index in needed(entities).iter().filter(|index| !index.is_key(&key)) {
        let name = indexes::name(reading, table, index, &named);
        indexes.push(indexes::creation(reading, table, index, &name, false));
        named.push(name);
    }
    let whole = |stands_in: bool| {
        let last = said.len() + usize::from(closing.is_some());
        let mut lines: Vec<String> = Vec::new();
        for (nth, (_, column)) in said.iter().enumerate() {
            let comma = if nth + 1 < last { "," } else { "" };
            lines.push(match &column.to_write {
                Some((_, stand_in)) if stands_in => format!("    {stand_in}{comma}"),
                Some((line, _)) => format!("    {}{comma} {}", column.sql, note(line)),
                None => format!("    {}{comma}", column.sql),
            });
        }
        lines.extend(
            closing
                .iter()
                .map(|line| format!("    {}", line.trim_start())),
        );
        let made = format!("CREATE TABLE {table_name} (\n{}\n);", lines.join("\n"));
        [vec![made], indexes.clone()].concat()
    };
    let to_write = said.iter().any(|(_, column)| column.to_write.is_some());
    Piece {
        rehearsed: to_write.then(|| whole(true)),
        ..Piece::shared(
            format!("create_{}", table.name),
            whole(false),
            vec![format!("DROP TABLE {table_name};")],
        )
    }
}

/// Whether `by` points to the very key `table` is made with.
fn itself(reading: &Reading, table: &Name, by: &RelationInfo, key: &[String]) -> bool {
    let target = (by.target)();
    reading.table_of(target) == *table && key == [name(target, target.key[0])]
}

/// The key of `entity` made that of `table`, which has none, or another: that one is the developer's
/// to write, for what points to it is lost with it.
pub(super) fn key(reading: &Reading, table: &Name, entity: &EntityInfo) -> (Piece, String) {
    let names = reading.names();
    let (of, key) = (names.relation(table), named(entity, entity.key));
    let file = format!("change_{}", table.name);
    let mut indexes = reading.standing.table(table).into_iter();
    let held = indexes.find_map(|table| table.indexes.iter().find(|index| index.primary));
    let list = names.list(&key);
    if let Some(held) = held {
        let said = format!(
            "to write: its key is ({}), and the one that stands is ({})",
            key.join(", "),
            held.columns.join(", ")
        );
        let written = names.one(&held.name);
        let held = names.list(&held.columns);
        let swapped = |list: &str| {
            format!("ALTER TABLE {of} DROP CONSTRAINT {written}, ADD PRIMARY KEY ({list});")
        };
        let undone = vec![note("to write: what undoes it"), commented(&swapped(&held))];
        let up = vec![note(&said), commented(&swapped(&list))];
        let piece = Piece {
            rehearsed: Some(vec![swapped(&list)]),
            ..Piece::alone(file, up, Undone::By(undone))
        };
        return (piece, said);
    }
    let given = derived(&table.name, &[], Suffix::PrimaryKey);
    let constraint = free(&given, |name| {
        reading.standing.taken.contains(&table.beside(name))
    });
    let constraint = names.one(&constraint);
    let up = vec![
        reads(&of),
        fails(&format!(
            "two rows have the same {}, or one has none",
            key.join(", ")
        )),
        format!("ALTER TABLE {of} ADD CONSTRAINT {constraint} PRIMARY KEY ({list});"),
    ];
    let undone = vec![format!("ALTER TABLE {of} DROP CONSTRAINT {constraint};")];
    (
        Piece::alone(file, up, Undone::By(undone)),
        "made its key".into(),
    )
}

/// `old`, which stands, called `new` from now on: its rows stay, with all that is on it, and what was
/// named after it is named after `new`.
pub(super) fn rename(reading: &Reading, old: &Name, new: &Name) -> (Piece, Vec<(Object, Object)>) {
    let names = reading.names();
    let (mut up, mut down) = renamed(names, "TABLE", old, new, Names::relation);
    up.splice(0..0, stops(reading, &names.said(old), &old.name, true));
    let followed = follow(reading, old, new, str::to_owned);
    up.extend(followed.up);
    down.splice(0..0, followed.down);
    let piece = Piece::shared(format!("rename_{}", old.name), up, down);
    (piece, followed.renamed)
}

/// `table`, gone with its rows.
pub(super) fn drop(reading: &Reading, table: &Name) -> Piece {
    let names = reading.names();
    let said = names.said(table);
    let mut up = stops(reading, &said, &table.name, false);
    up.push(format!("DROP TABLE {};", names.relation(table)));
    Piece::alone(
        format!("drop_{}", table.name),
        up,
        Undone::Never(format!("the rows of {said} are gone")),
    )
}

/// The schema `name`, which nothing is yet.
pub(super) fn schema(reading: &Reading, name: &str) -> Piece {
    let written = reading.names().one(name);
    Piece::shared(
        format!("create_{name}"),
        vec![format!("CREATE SCHEMA {written};")],
        vec![format!("DROP SCHEMA {written};")],
    )
}
