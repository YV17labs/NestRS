//! What a new name takes with it: the statements giving it, and each index and key named after it.

use super::names::{Name, Names, Suffix, derived, free};
use super::object::Object;
use super::rehearsal::Reading;

/// What takes a new name with its table or its column, in the order it is written.
#[derive(Default)]
pub(super) struct Followed {
    pub(super) up: Vec<String>,
    pub(super) down: Vec<String>,
    /// Each index and foreign key: what it was, and is.
    pub(super) renamed: Vec<(Object, Object)>,
}

/// The statements making `old`, a `kind` of thing, `new`; then those undoing them.
pub(super) fn renamed<'a>(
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
        let (suffix, columns) = match index.primary {
            true => (Suffix::PrimaryKey, &[][..]),
            false => (Suffix::of(index.unique, index.live), &index.columns[..]),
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
