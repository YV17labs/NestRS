//! What a table that stands has and an entity has no word for, so that nothing compares it.

use nest_rs_database::__private::{Leftover, leftovers};

use super::columns::{is_computed, is_given, literal, name};
use super::drafting::Drafting;
use super::names::Name;
use super::object::Object;
use super::standing::StandingTable;

impl Drafting {
    /// A line for each, on what an entity reads and this draft did not make.
    pub(super) fn unchecked(&self) -> Vec<String> {
        let standing = self.reading.standing.tables.iter();
        let stood = standing.filter(|table| !self.made.contains(&table.name));
        let mut lines: Vec<_> = stood.flat_map(|table| self.of_table(table)).collect();
        let mut met = self.differences();
        // An answer said that a trigger fills one computed.
        met.retain(|met| {
            let computed = met
                .column
                .is_some_and(|place| is_computed(met.entity, place));
            !computed && self.is_left_to_a_trigger(met)
        });
        for met in met {
            let table = self.reading.table_of(met.entity);
            let trigger = self.reading.trigger(&table).unwrap_or_default();
            let name = met.column.map(|place| name(met.entity, place));
            let column = Object::Column(table.clone(), name.unwrap_or_default());
            lines.push(format!(
                "{} has no default, and the trigger {trigger} may fill it",
                column.said(&self.reading)
            ));
        }
        lines
    }

    fn of_table(&self, table: &StandingTable) -> Vec<String> {
        let entities = self.reading.entities_of(&table.name);
        let Some(shape) = self
            .reading
            .shape(&table.name)
            .filter(|_| !entities.is_empty())
        else {
            return Vec::new();
        };
        let left = leftovers(entities, shape);
        let said = |of: fn(Name, String) -> Object, name: &str| {
            of(table.name.clone(), name.to_owned()).said(&self.reading)
        };
        let mut lines = Vec::new();
        let columns = table.columns.iter();
        for held in columns.filter(|held| !left.contains(&Leftover::Column(held.name.clone()))) {
            let column = said(Object::Column, &held.name);
            if let Some(length) = held.length() {
                lines.push(format!(
                    "{column} is {length}, a limit its field does not say"
                ));
            }
            let mut read = entities.iter().flat_map(|entity| {
                let places = 0..entity.columns.len();
                places.map(move |place| (*entity, place))
            });
            let given = read
                .all(|(entity, place)| name(entity, place) != held.name || is_given(entity, place));
            if let Some(default) = held.default.as_deref().filter(|_| given && held.filled) {
                lines.push(format!(
                    "{column} has the default {}, which its field does not say",
                    literal(default)
                ));
            }
            let mut added = self.unfilled.iter();
            let added = added.any(|(of, name)| *of == table.name && *name == held.name);
            if let Some(computed) = held.computed.as_ref().filter(|_| !added) {
                lines.push(format!("{column} is computed as {computed}"));
            }
        }
        let indexes = table.indexes.iter();
        for held in indexes.filter(|held| !left.contains(&Leftover::Index(held.name.clone()))) {
            let index = said(Object::Index, &held.name);
            if held.method != "btree" {
                lines.push(format!("{index} is a {} index, no btree", held.method));
            }
            if held.unique && held.nulls_not_distinct {
                lines.push(format!("{index} refuses two rows that hold a null"));
            }
        }
        lines
    }
}
