//! A type of labels, and each of its labels.

use std::collections::BTreeMap;

use nest_rs_database::__private::{EntityInfo, SqlType, text_in_sql};

use super::names::Name;
use super::piece::Piece;
use super::rehearsal::Reading;

/// A type of labels the entities say: its labels in the order of the variants, and the first field
/// that reads it.
pub(super) struct Said {
    pub(super) labels: Vec<&'static str>,
    pub(super) by: (&'static EntityInfo, usize),
}

/// Each type of labels `entities` say, by where it stands or is to.
pub(super) fn said(reading: &Reading, entities: &[&'static EntityInfo]) -> BTreeMap<Name, Said> {
    let mut said: BTreeMap<Name, Said> = BTreeMap::new();
    for entity in entities {
        for (place, column) in entity.columns.iter().enumerate() {
            let (SqlType::Enum(name, labels) | SqlType::Array(&SqlType::Enum(name, labels))) =
                column.sql
            else {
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
