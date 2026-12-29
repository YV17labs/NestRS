//! A table, as its entities say it.

use nest_rs_database::__private::{EntityInfo, RelationInfo};

use super::columns::{Definition, definition, name, named};
use super::foreign_keys::{inline, may_point};
use super::names::{Name, Suffix, derived, is_given};
use super::piece::{Piece, note};
use super::rehearsal::Reading;

/// The entity whose key is the table's: the one whose key is `id`, else the first by its name.
pub(super) fn keyed(entities: &[&'static EntityInfo]) -> &'static EntityInfo {
    let by_id = |entity: &&&'static EntityInfo| named(entity, entity.key) == ["id"];
    entities.iter().find(by_id).unwrap_or(&entities[0])
}

/// `table`, which nothing is yet, as each of its `entities` says it: the columns of the first are
/// followed by those the others alone read.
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
                end.push_str(&constraint(reading, table));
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
        let named = constraint(reading, table);
        format!("{named} PRIMARY KEY ({})", names.list(&key))
    });
    let table_name = names.relation(table);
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
        format!("CREATE TABLE {table_name} (\n{}\n);", lines.join("\n"))
    };
    let to_write = said.iter().any(|(_, column)| column.to_write.is_some());
    Piece {
        rehearsed: to_write.then(|| vec![whole(true)]),
        ..Piece::shared(
            format!("create_{}", table.name),
            vec![whole(false)],
            vec![format!("DROP TABLE {table_name};")],
        )
    }
}

/// Whether `by` points to the very key `table` is made with.
fn itself(reading: &Reading, table: &Name, by: &RelationInfo, key: &[String]) -> bool {
    let target = (by.target)();
    reading.standing.table_of(&target.table.to_string()) == *table
        && key == [name(target, target.key[0])]
}

/// The name of the key of `table`, where Postgres would cut it.
fn constraint(reading: &Reading, table: &Name) -> String {
    match is_given(&table.name, &[], Suffix::PrimaryKey) {
        true => String::new(),
        false => {
            let named = derived(&table.name, &[], Suffix::PrimaryKey);
            format!(" CONSTRAINT {}", reading.names().one(&named))
        }
    }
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
