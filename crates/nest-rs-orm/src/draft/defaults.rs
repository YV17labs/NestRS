//! The default of a column that stands, held to the constant its entity says. The boot is silent on
//! it: an insert writes the constant itself, and only another writer meets the table's own.

use std::collections::BTreeSet;

use super::columns::{literal, name, set_default};
use super::drafting::Drafting;
use super::names::Name;
use super::object::Object;
use crate::ended::Ended;

/// A column of a table, and the constant that fills it.
struct Filled {
    table: Name,
    column: String,
    constant: String,
    /// The entity that says it first.
    by: &'static str,
}

impl Drafting {
    /// Give each column its constant, where the server prints another default for it, or none.
    pub(super) async fn settle_defaults(&mut self) -> Result<(), Ended> {
        for filled in self.filled() {
            let Filled {
                table,
                column,
                constant,
                by,
            } = filled;
            let Some(standing) = self.reading.standing.column(&table, &column) else {
                continue;
            };
            let held = standing.default.clone();
            if held.as_deref().map(literal) == Some(&constant) {
                continue;
            }
            let of = self.reading.names().relation(&table);
            let piece = set_default(&self.reading, &table, &column, &constant);
            let printed = self.rehearsal.printed(&of, &column, &piece.plays()).await?;
            if printed.is_some() && printed == held {
                continue;
            }
            let (stands, mut words) = match held.as_deref().map(literal) {
                None => ("it has no default".to_owned(), "added".to_owned()),
                Some(held) => (format!("its default is {held}"), "changed".to_owned()),
            };
            self.touch(&Object::Table(table));
            self.play(piece).await?.told(&mut words);
            self.say(&format!(
                "{by}.{column}: {stands}, and the field says {constant}; {words}"
            ));
            self.read().await?;
        }
        Ok(())
    }

    /// Each column that stands and an entity fills by a constant, once.
    fn filled(&self) -> Vec<Filled> {
        let mut met = BTreeSet::new();
        let mut filled = Vec::new();
        for entity in &self.reading.entities {
            let table = self.reading.table_of(entity);
            let shape = self.reading.shape(&table);
            for place in 0..entity.columns.len() {
                let Some(constant) = entity.constant(place) else {
                    continue;
                };
                let column = name(entity, place);
                let mut columns = shape.iter().flat_map(|shape| &shape.columns);
                let computed = columns.any(|held| held.name == column && held.generated);
                if !computed && met.insert((table.clone(), column.clone())) {
                    filled.push(Filled {
                        table: table.clone(),
                        column,
                        constant,
                        by: entity.name,
                    });
                }
            }
        }
        filled
    }
}
