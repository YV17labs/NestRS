//! What a table that stands has and an entity has no word for, or says and the draft leaves: nothing
//! compares it, and the developer is told.

use nest_rs_database::__private::{ColumnSize, Leftover, leftovers};

use super::columns::{Fills, fills, is_computed, literal, name};
use super::drafting::Drafting;
use super::labels::misordered;
use super::names::Name;
use super::object::Object;
use super::standing::{StandingColumn, StandingTable};

impl Drafting {
    /// A line for each on the tables this draft changes, on every table where it changes nothing;
    /// and each thing the entities say that it leaves as it is.
    pub(super) fn unchecked(&self) -> Vec<String> {
        let tables = self.standing().filter(|table| self.lists(table));
        let mut lines: Vec<_> = tables.flat_map(|table| self.of_table(table)).collect();
        lines.extend(self.left_to_triggers());
        lines.extend(self.misordered());
        lines
    }

    /// How many lines there are on the other tables.
    pub(super) fn elsewhere(&self) -> usize {
        let tables = self.standing().filter(|table| !self.lists(table));
        tables.map(|table| self.of_table(table).len()).sum()
    }

    /// The tables this draft did not make.
    fn standing(&self) -> impl Iterator<Item = &StandingTable> {
        let standing = self.reading.standing.tables.iter();
        standing.filter(|table| !self.made.contains(&table.name))
    }

    fn lists(&self, table: &StandingTable) -> bool {
        self.is_empty() || self.touched.contains(&table.name)
    }

    fn left_to_triggers(&self) -> Vec<String> {
        let mut met = self.differences();
        // An answer said that a trigger fills one computed.
        met.retain(|met| {
            let computed = met
                .column
                .is_some_and(|place| is_computed(met.entity, place));
            !computed && self.is_left_to_a_trigger(met)
        });
        let lines = met.into_iter().map(|met| {
            let table = self.reading.table_of(met.entity);
            let trigger = self.reading.trigger(&table).unwrap_or_default();
            let name = met.column.map(|place| name(met.entity, place));
            let column = Object::Column(table.clone(), name.unwrap_or_default());
            format!(
                "{} has no default, and the trigger {trigger} may fill it",
                column.said(&self.reading)
            )
        });
        lines.collect()
    }

    /// Each type whose labels its enum orders otherwise. No condition compares two, and no query of
    /// `Repo` orders by one.
    fn misordered(&self) -> Vec<String> {
        let types = self.types();
        let lines = types.iter().filter_map(|(name, said)| {
            let held = self.reading.standing.of_type(name)?;
            let (held, wanted) = misordered(&said.labels, &held.labels)?;
            let of = Object::Type(name.clone()).said(&self.reading);
            Some(format!(
                "{of} is ordered {}, and its enum {}: --reorder {of} makes ORDER BY, < and > follow \
                 the enum, and writes each table that stores it again",
                held.join(", "),
                wanted.join(", ")
            ))
        });
        lines.collect()
    }

    fn of_table(&self, table: &StandingTable) -> Vec<String> {
        let entities = self.reading.entities_of(&table.name);
        let shape = self.reading.shape(&table.name);
        let Some(shape) = shape.filter(|_| !entities.is_empty()) else {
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
            lines.extend(
                self.unsaid_size(table, held)
                    .map(|size| format!("{column} is {size}")),
            );
            let default = held.default.as_deref().filter(|_| held.filled);
            if let Some(default) = default.map(literal) {
                let otherwise = self.filled_otherwise(table, held, default);
                lines.extend(
                    otherwise.map(|why| format!("{column} has the default {default}, {why}")),
                );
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
            if held.ordered_otherwise {
                let on = held.definition.split_once(" USING btree ");
                let (_, on) = on.unwrap_or(("", &held.definition));
                lines.push(format!(
                    "{index} is built as {on}, which a search or a sort on it may not use"
                ));
            }
            if held.unique && held.nulls_not_distinct {
                lines.push(format!("{index} refuses two rows that hold a null"));
            }
        }
        lines
    }

    /// The bound of the column `held`, where no field says one and no line of its own does.
    fn unsaid_size(&self, table: &StandingTable, held: &StandingColumn) -> Option<String> {
        let shape = self.reading.column_shape(&table.name, &held.name)?;
        let size = shape.size;
        let entities = self.reading.entities_of(&table.name).iter();
        let columns = entities.flat_map(|entity| entity.columns);
        let mut read = columns.filter(|column| column.name.to_string() == held.name);
        let rounds = size.is_some_and(|size| size.rounds(None));
        if read.any(|column| column.size.is_some() || (rounds && !column.generated)) {
            return None;
        }
        // One the boot has no word for is in its text.
        let bound = size.map(|size| size.to_string());
        let bound = bound.or_else(|| held.length().map(ToOwned::to_owned))?;
        let word = size.and_then(ColumnSize::word);
        let word = word.map_or(String::new(), |word| format!(": `#[column({word})]`"));
        Some(format!("{bound}, a limit its field does not say{word}"))
    }

    /// What the fields of the column `held` say of its `default`, where it is not what they fill it
    /// with.
    fn filled_otherwise(
        &self,
        table: &StandingTable,
        held: &StandingColumn,
        default: &str,
    ) -> Option<String> {
        let entities = self.reading.entities_of(&table.name).iter();
        let read = entities.flat_map(|entity| {
            let places = 0..entity.columns.len();
            let places = places.filter(|place| name(entity, *place) == held.name);
            places.map(|place| (entity.name, fills(entity, place)))
        });
        let read: Vec<_> = read.collect();
        // Another entity leaves the column to it.
        if read.iter().any(|(_, fills)| *fills == Fills::Table) {
            return None;
        }
        let mut constants = read.iter().filter_map(|(entity, fills)| match fills {
            Fills::Constant(constant) => Some((entity, constant)),
            _ => None,
        });
        if let Some((first, constant)) = constants.next() {
            let (other, said) = constants.find(|(_, other)| *other != constant)?;
            return Some(format!("which {first} says, and {other} says {said}"));
        }
        let now = ["now()", "CURRENT_TIMESTAMP"].contains(&default);
        match read.first()? {
            (_, Fills::Now) => (!now).then(|| "and its field says now()".into()),
            (_, Fills::Insert) => {
                Some("and an insert of the entity writes its own value over it".into())
            }
            _ => Some("which its field does not say".into()),
        }
    }
}
