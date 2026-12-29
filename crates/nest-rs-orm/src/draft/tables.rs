//! A table, as its entities say it.

use nest_rs_database::__private::{EntityInfo, RelationInfo};

use super::columns::{Definition, definition, name, named, reads};
use super::foreign_keys::{inline, may_point};
use super::names::{Name, Names, Suffix, derived, free, is_given};
use super::object::Object;
use super::piece::{Piece, Undone, commented, note};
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
        note(&format!(
            "fails, and changes nothing, while two rows hold the same {}, or one holds none",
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
    let (mut up, mut down) = moved(names, "TABLE", old, new, Names::relation);
    up.insert(0, stops(&names.said(old)));
    let followed = follow(reading, old, new, str::to_owned);
    up.extend(followed.up);
    down.splice(0..0, followed.down);
    let piece = Piece::shared(format!("rename_{}", old.name), up, down);
    (piece, followed.renamed)
}

/// What takes a new name with its table or its column, in the order it is written.
#[derive(Default)]
pub(super) struct Followed {
    pub(super) up: Vec<String>,
    pub(super) down: Vec<String>,
    /// Each index and foreign key: what it was, and is.
    pub(super) renamed: Vec<(Object, Object)>,
}

/// The statements making `old`, a `kind` of thing, `new`; then those undoing them.
pub(super) fn moved<'a>(
    names: Names<'a>,
    kind: &str,
    old: &Name,
    new: &Name,
    written: fn(Names<'a>, &Name) -> String,
) -> (Vec<String>, Vec<String>) {
    let (mut up, mut down) = (Vec::new(), Vec::new());
    let there = new.beside(&old.name);
    let alter = |of: &Name| format!("ALTER {kind} {}", written(names, of));
    if old.schema != new.schema {
        let schema = |name: &Name| names.one(&name.schema);
        up.push(format!("{} SET SCHEMA {};", alter(old), schema(new)));
        down.push(format!("{} SET SCHEMA {};", alter(&there), schema(old)));
    }
    if old.name != new.name {
        let name = |name: &Name| names.one(&name.name);
        up.push(format!("{} RENAME TO {};", alter(&there), name(new)));
        down.insert(0, format!("{} RENAME TO {};", alter(new), name(old)));
    }
    (up, down)
}

/// What gives each index and foreign key of `old` that bore the name derived from it the one derived
/// from `new`, `column` saying what each of its columns is called now. `new` is what `old` is called
/// by then.
pub(super) fn follow(
    reading: &Reading,
    old: &Name,
    new: &Name,
    column: impl Fn(&str) -> String,
) -> Followed {
    let names = reading.names();
    let mut followed = Followed::default();
    let Some(table) = reading.standing.table(old) else {
        return followed;
    };
    let now = |columns: &[String]| columns.iter().map(|one| column(one)).collect::<Vec<_>>();
    for index in &table.indexes {
        let (suffix, columns) = match (index.primary, index.unique, index.live) {
            (true, ..) => (Suffix::PrimaryKey, &[][..]),
            (_, true, true) => (Suffix::UniqueLive, &index.columns[..]),
            (_, true, false) => (Suffix::Unique, &index.columns[..]),
            _ => (Suffix::Index, &index.columns[..]),
        };
        let wanted = derived(&new.name, &now(columns), suffix);
        if index.name != derived(&old.name, columns, suffix) || index.name == wanted {
            continue;
        }
        let taken = |name: &str| reading.standing.taken.contains(&new.beside(name));
        let wanted = free(&wanted, taken);
        let renamed = |from: &str, to: &str| {
            let from = names.relation(&new.beside(from));
            format!("ALTER INDEX {from} RENAME TO {};", names.one(to))
        };
        followed.up.push(renamed(&index.name, &wanted));
        followed.down.insert(0, renamed(&wanted, &index.name));
        let was = Object::Index(old.clone(), index.name.clone());
        let is = Object::Index(new.clone(), wanted);
        followed.renamed.push((was, is));
    }
    for key in &table.foreign_keys {
        let wanted = derived(&new.name, &now(&key.columns), Suffix::ForeignKey);
        if key.name != derived(&old.name, &key.columns, Suffix::ForeignKey) || key.name == wanted {
            continue;
        }
        let wanted = free(&wanted, |name| table.constraints.contains(name));
        let of = names.relation(new);
        let renamed = |from: &str, to: &str| {
            let (from, to) = (names.one(from), names.one(to));
            format!("ALTER TABLE {of} RENAME CONSTRAINT {from} TO {to};")
        };
        followed.up.push(renamed(&key.name, &wanted));
        followed.down.insert(0, renamed(&wanted, &key.name));
        let was = Object::ForeignKey(old.clone(), key.name.clone());
        let is = Object::ForeignKey(new.clone(), wanted);
        followed.renamed.push((was, is));
    }
    followed
}

/// That a release still running fails on `what`, which this takes from it.
pub(super) fn stops(what: &str) -> String {
    note(&format!(
        "a release still running that reads {what} fails from the moment this is applied"
    ))
}

/// `table`, gone with its rows.
pub(super) fn drop(reading: &Reading, table: &Name) -> Piece {
    let names = reading.names();
    let said = names.said(table);
    Piece::alone(
        format!("drop_{}", table.name),
        vec![
            stops(&said),
            format!("DROP TABLE {};", names.relation(table)),
        ],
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
