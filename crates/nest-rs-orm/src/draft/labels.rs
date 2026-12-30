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

/// Where `label` goes among `held`, as `said` orders them: Postgres compares by that order.
fn place(label: &str, said: &[&str], held: &[&str]) -> usize {
    let before = said.iter().take_while(|one| **one != label);
    let before = before.filter_map(|one| held.iter().position(|held| held == one));
    before.last().map_or(0, |before| before + 1)
}

/// The end of the statement adding a label at `place` among `held`, empty where it is the last.
fn beside(place: usize, held: &[&str]) -> String {
    match (place, held.get(place)) {
        (_, None) => String::new(),
        (0, Some(first)) => format!(" BEFORE {}", text_in_sql(first)),
        _ => format!(" AFTER {}", text_in_sql(held[place - 1])),
    }
}

/// Each of `labels`, of those `said`, added to the type `name`, which stands. What uses one needs it
/// committed.
pub(super) fn add(reading: &Reading, name: &Name, labels: &[&str], said: &[&str]) -> Piece {
    let was = held(reading, name);
    let mut held = was.clone();
    let added = labels.iter().map(|label| {
        let place = place(label, said, &held);
        let added = format!(
            "ALTER TYPE {} ADD VALUE {}{};",
            reading.names().of_type(name),
            text_in_sql(label),
            beside(place, &held)
        );
        held.insert(place, label);
        added
    });
    let up = added.collect();
    let mut down: Vec<_> = labels.iter().map(|label| holds(label)).collect();
    down.extend(remade(reading, name, &was, stood));
    Piece::alone(format!("label_{}", name.name), up, Undone::By(down))
}

/// The labels of the type `name`, as it stands.
fn held<'a>(reading: &'a Reading, name: &Name) -> Vec<&'a str> {
    let held = reading.standing.of_type(name);
    let held = held.map_or(&[][..], |held| &held.labels);
    held.iter().map(String::as_str).collect()
}

/// The type `name` without the labels `gone`, which no variant reads, and with the `first` of the
/// others in that order, where one is given: every table that stores it is written again once.
pub(super) fn remake(
    reading: &Reading,
    name: &Name,
    gone: &[&str],
    first: Option<&[&str]>,
) -> Piece {
    let held = held(reading, name);
    let written: Vec<_> = gone.iter().map(|label| text_in_sql(label)).collect();
    let mut up = Vec::new();
    for (label, written) in gone.iter().zip(&written) {
        up.extend(stops(reading, written, label, true));
    }
    up.extend(gone.iter().map(|label| holds(label)));
    let left = held.iter().filter(|label| !gone.contains(label));
    let mut left: Vec<_> = left.copied().collect();
    if let Some(first) = first {
        up.push(note(
            "ORDER BY, < and > on it follow the new order from the moment this is applied",
        ));
        // Those no variant reads after the others.
        left.sort_by_key(|label| {
            let place = first.iter().position(|one| one == label);
            place.unwrap_or(first.len())
        });
    }
    // One it was the default of is left without any.
    up.extend(remade(reading, name, &left, |stored| {
        stood(stored).filter(|default| !written.contains(default))
    }));
    let file = match (gone, first) {
        ([label], None) => format!("drop_{}_{label}", name.name),
        ([], _) => format!("reorder_{}", name.name),
        _ => format!("change_{}", name.name),
    };
    let down = remade(reading, name, &held, stood);
    Piece::alone(file, up, Undone::By(down))
}

/// `old`, a label of the type `name`, called `new` from now on: a row that holds it holds the new
/// one.
pub(super) fn rename(reading: &Reading, name: &Name, old: &str, new: &str) -> Piece {
    let of = reading.names().of_type(name);
    let (old_label, new_label) = (text_in_sql(old), text_in_sql(new));
    let renamed = |from: &str, to: &str| format!("ALTER TYPE {of} RENAME VALUE {from} TO {to};");
    let mut up = stops(reading, &old_label, old, true);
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
    up.splice(0..0, stops(reading, &names.said(old), &old.name, true));
    Piece::shared(format!("rename_{}", old.name), up, down)
}

/// The type `held`, which nothing is stored in, gone.
pub(super) fn drop_type(reading: &Reading, held: &StandingType) -> Piece {
    let labels: Vec<_> = held.labels.iter().map(String::as_str).collect();
    let gone = format!("DROP TYPE {};", reading.names().of_type(&held.name));
    let made = creation(reading, &held.name, &labels);
    // No column holds it, and a function may cast to it.
    let mut up = stops(reading, &held.name.name, &held.name.name, true).split_off(1);
    up.push(gone);
    Piece::shared(format!("drop_{}", held.name.name), up, vec![made])
}

/// The default `stored` has.
fn stood(stored: &Stored) -> Option<String> {
    stored.default.as_deref().map(literal).map(str::to_owned)
}

fn holds(label: &str) -> String {
    fails(&format!("a row still has {}", text_in_sql(label)))
}

/// The type `name` made again of `labels`, for Postgres takes none off one: each column it is
/// stored in goes to the new one by its text, and takes `default` again, those of a table together.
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
    let stored = stored.map_or(&[][..], |held| &held.stored_in);
    for stored in stored.chunk_by(|one, next| one.table == next.table) {
        let mut ways = Vec::new();
        for stored in stored {
            let column = names.one(&stored.column);
            let list = if stored.list { "[]" } else { "" };
            if stored.default.is_some() {
                ways.push(format!("ALTER COLUMN {column} DROP DEFAULT"));
            }
            ways.push(format!(
                "ALTER COLUMN {column} TYPE {written}{list} USING \
                 {column}::text{list}::{written}{list}"
            ));
            if let Some(default) = default(stored) {
                ways.push(format!("ALTER COLUMN {column} SET DEFAULT {default}"));
            }
        }
        let of = names.relation(&stored[0].table);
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
        for (label, said, held, end) in cases {
            let end_of = beside(place(label, &said, held), held);
            assert_eq!(end_of, end, "{label} in {held:?}");
        }
    }
}
