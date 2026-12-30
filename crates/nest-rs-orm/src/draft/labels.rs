//! A type of labels, and each of its labels.

use std::collections::BTreeMap;

use nest_rs_database::__private::{EntityInfo, text_in_sql};

use super::columns::{altered, literal};
use super::names::{Name, Names, free};
use super::notes::{fails, note, rewrites, stops};
use super::piece::{Piece, Undone};
use super::rehearsal::Reading;
use super::renames;
use super::standing::{StandingType, Stored};

/// A type of labels the entities say: its labels in the order of the variants, and the first field
/// that reads it.
pub(super) struct Said {
    pub(super) labels: Vec<&'static str>,
    pub(super) by: (&'static EntityInfo, usize),
}

/// The labels both `said` and `held` have, in the order of `held` then of `said`, where they are two.
pub(super) fn misordered<'a>(
    said: &[&'a str],
    held: &[String],
) -> Option<(Vec<&'a str>, Vec<&'a str>)> {
    let read = held.iter();
    let read = read.filter_map(|held| said.iter().find(|label| *label == held));
    let read: Vec<_> = read.copied().collect();
    let mut said = said.to_vec();
    said.retain(|label| read.contains(label));
    (read != said).then_some((read, said))
}

/// Each type of labels `entities` say, by where it stands or is to.
pub(super) fn said(reading: &Reading, entities: &[&'static EntityInfo]) -> BTreeMap<Name, Said> {
    let mut said: BTreeMap<Name, Said> = BTreeMap::new();
    for entity in entities {
        for (place, column) in entity.columns.iter().enumerate() {
            let Some((name, labels)) = column.sql.labelled() else {
                continue;
            };
            let one = said.entry(reading.standing.type_of(name));
            let one = one.or_insert_with(|| Said {
                labels: Vec::new(),
                by: (entity, place),
            });
            for label in labels {
                if !one.labels.contains(label) {
                    one.labels.push(label);
                }
            }
        }
    }
    said
}

/// The statement making the type `name` of `labels`.
pub(super) fn creation(reading: &Reading, name: &Name, labels: &[&str]) -> String {
    let labels: Vec<_> = labels.iter().map(|label| text_in_sql(label)).collect();
    let name = reading.names().of_type(name);
    format!("CREATE TYPE {name} AS ENUM ({});", labels.join(", "))
}

/// The type `name`, which nothing has yet.
pub(super) fn create(reading: &Reading, name: &Name, labels: &[&str]) -> Piece {
    Piece::shared(
        format!("create_{}", name.name),
        vec![creation(reading, name, labels)],
        vec![format!("DROP TYPE {};", reading.names().of_type(name))],
    )
}

/// Where `label` goes among `held`, as `said` orders them: Postgres compares by that order. The end
/// of the statement, empty where it is the last.
fn place(label: &str, said: &[&str], held: &[String]) -> String {
    let before = said.iter().take_while(|one| **one != label);
    let before = before.filter(|one| held.iter().any(|held| held == *one));
    match (before.last(), held.first()) {
        (Some(before), _) if held.last().is_some_and(|last| last == before) => String::new(),
        (Some(before), _) => format!(" AFTER {}", text_in_sql(before)),
        (None, Some(first)) => format!(" BEFORE {}", text_in_sql(first)),
        (None, None) => String::new(),
    }
}

/// `label`, one of `said`, added to the type `name`, which stands. What uses it needs it committed.
pub(super) fn add(reading: &Reading, name: &Name, label: &str, said: &[&str]) -> Piece {
    let held = reading.standing.of_type(name);
    let held = held.map_or(&[][..], |held| &held.labels);
    let up = format!(
        "ALTER TYPE {} ADD VALUE {}{};",
        reading.names().of_type(name),
        text_in_sql(label),
        place(label, said, held)
    );
    let mut down = vec![holds(label)];
    let held: Vec<_> = held.iter().map(String::as_str).collect();
    down.extend(remade(reading, name, &held, stood));
    Piece::alone(format!("label_{}", name.name), vec![up], Undone::By(down))
}

/// `label`, which no variant reads, taken off the type `name`.
pub(super) fn drop(reading: &Reading, name: &Name, label: &str) -> Piece {
    let held = reading.standing.of_type(name);
    let held = held.map_or(&[][..], |held| &held.labels);
    let held: Vec<_> = held.iter().map(String::as_str).collect();
    let left: Vec<_> = held.iter().copied().filter(|one| *one != label).collect();
    let written = text_in_sql(label);
    let mut up = stops(reading, &written, label);
    up.push(holds(label));
    // One it was the default of is left without any.
    up.extend(remade(reading, name, &left, |stored| {
        stood(stored).filter(|default| *default != written)
    }));
    let down = remade(reading, name, &held, stood);
    Piece::alone(format!("drop_{}_{label}", name.name), up, Undone::By(down))
}

/// The type `name` in the order of `said`, the labels no variant reads after them.
pub(super) fn reorder(reading: &Reading, name: &Name, said: &[&str]) -> Piece {
    let held = reading.standing.of_type(name);
    let held = held.map_or(&[][..], |held| &held.labels);
    let held: Vec<_> = held.iter().map(String::as_str).collect();
    let unread = held.iter().filter(|label| !said.contains(label));
    let ordered: Vec<_> = said.iter().chain(unread).copied().collect();
    let follows =
        note("ORDER BY, < and > on it follow the new order from the moment this is applied");
    let up = [vec![follows], remade(reading, name, &ordered, stood)].concat();
    let down = remade(reading, name, &held, stood);
    Piece::alone(format!("reorder_{}", name.name), up, Undone::By(down))
}

/// `old`, a label of the type `name`, called `new` from now on: a row that holds it holds the new
/// one.
pub(super) fn rename(reading: &Reading, name: &Name, old: &str, new: &str) -> Piece {
    let of = reading.names().of_type(name);
    let (old_label, new_label) = (text_in_sql(old), text_in_sql(new));
    let renamed = |from: &str, to: &str| format!("ALTER TYPE {of} RENAME VALUE {from} TO {to};");
    let mut up = stops(reading, &old_label, old);
    up.push(renamed(&old_label, &new_label));
    Piece::shared(
        format!("rename_{}_{old}", name.name),
        up,
        vec![renamed(&new_label, &old_label)],
    )
}

/// The type `old` called `new` from now on.
pub(super) fn rename_type(reading: &Reading, old: &Name, new: &Name) -> Piece {
    let names = reading.names();
    let (mut up, down) = renames::renamed(names, "TYPE", old, new, Names::of_type);
    up.splice(0..0, stops(reading, &names.said(old), &old.name));
    Piece::shared(format!("rename_{}", old.name), up, down)
}

/// The type `held`, which nothing is stored in, gone.
pub(super) fn drop_type(reading: &Reading, held: &StandingType) -> Piece {
    let labels: Vec<_> = held.labels.iter().map(String::as_str).collect();
    let gone = format!("DROP TYPE {};", reading.names().of_type(&held.name));
    let made = creation(reading, &held.name, &labels);
    Piece::shared(format!("drop_{}", held.name.name), vec![gone], vec![made])
}

/// The default `stored` has.
fn stood(stored: &Stored) -> Option<String> {
    stored.default.as_deref().map(literal).map(str::to_owned)
}

fn holds(label: &str) -> String {
    fails(&format!("a row still has {}", text_in_sql(label)))
}

/// The type `name` made again of `labels`, for Postgres takes none off one: each column it is
/// stored in goes to the new one by its text, and takes `default` again.
fn remade(
    reading: &Reading,
    name: &Name,
    labels: &[&str],
    default: impl Fn(&Stored) -> Option<String>,
) -> Vec<String> {
    let names = reading.names();
    let old = free(&format!("{}_old", name.name), |old| {
        let old = name.beside(old);
        reading.standing.of_type(&old).is_some() || reading.standing.taken.contains(&old)
    });
    let written = names.of_type(name);
    let mut remade = vec![
        format!("ALTER TYPE {written} RENAME TO {};", names.one(&old)),
        creation(reading, name, labels),
    ];
    let stored = reading.standing.of_type(name);
    for stored in stored.into_iter().flat_map(|held| &held.stored_in) {
        let (column, list) = (
            names.one(&stored.column),
            if stored.list { "[]" } else { "" },
        );
        let mut ways = vec![format!(
            "ALTER COLUMN {column} TYPE {written}{list} USING {column}::text{list}::{written}{list}"
        )];
        if stored.default.is_some() {
            ways.insert(0, format!("ALTER COLUMN {column} DROP DEFAULT"));
        }
        if let Some(default) = default(stored) {
            ways.push(format!("ALTER COLUMN {column} SET DEFAULT {default}"));
        }
        let of = names.relation(&stored.table);
        remade.extend([rewrites(&of), altered(&of, &ways)]);
    }
    remade.push(format!("DROP TYPE {};", names.of_type(&name.beside(&old))));
    remade
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_is_compared_by_the_labels_both_hold() {
        let held = |labels: &[&str]| labels.iter().map(ToString::to_string).collect::<Vec<_>>();
        let said = ["late", "new", "sent"];
        assert_eq!(misordered(&said, &held(&["late", "gone", "sent"])), None);
        assert_eq!(
            misordered(&said, &held(&["sent", "gone", "late"])),
            Some((vec!["sent", "late"], vec!["late", "sent"]))
        );
    }

    #[test]
    fn a_label_goes_where_its_variant_stands() {
        let cases = [
            ("late", ["sent", "late"], &["sent"][..], ""),
            ("late", ["sent", "late"], &["sent", "paid"], " AFTER 'sent'"),
            ("new", ["new", "sent"], &["sent"], " BEFORE 'sent'"),
            ("new", ["gone", "new"], &["it's"], " BEFORE 'it''s'"),
            ("new", ["new", "sent"], &[], ""),
        ];
        for (label, said, held, place) in cases {
            let held: Vec<_> = held.iter().map(ToString::to_string).collect();
            assert_eq!(
                super::place(label, &said, &held),
                place,
                "{label} in {held:?}"
            );
        }
    }
}
