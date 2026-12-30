//! [`Leftover`] — what a table holds and none of its entities says.

use std::cmp::Reverse;

use crate::difference::answers;
use crate::entity::EntityInfo;
use crate::table_shape::{IndexShape, TableShape};

/// One thing a table holds and none of its entities says, by its name.
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2, matched whole by nest-rs-orm's draft"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leftover {
    /// A column no field reads.
    Column(String),
    /// An index beside the one that does what each entity says.
    Index(String),
    /// A foreign key beside the one that serves each relation.
    ForeignKey(String),
}

/// What `held` holds and none of `entities`, all of its table, says: its columns, then its indexes
/// and its foreign keys by name.
pub fn leftovers(entities: &[&'static EntityInfo], held: &TableShape) -> Vec<Leftover> {
    let shapes: Vec<_> = entities.iter().map(|of| TableShape::from(*of)).collect();
    let columns = held.columns.iter().map(|column| &column.name);
    let columns = columns.filter(|name| {
        let mut said = shapes.iter().flat_map(|said| &said.columns);
        !said.any(|column| column.name == **name)
    });
    let mut left: Vec<_> = columns.cloned().map(Leftover::Column).collect();

    // Each index said is one held: one that another index says already, or a second stays for
    // nothing; else the shortest, or a longer one passes for it and stays unsaid.
    let mut said: Vec<&IndexShape> = Vec::new();
    for unique in [true, false] {
        for shape in &shapes {
            for index in shape.indexes.iter().filter(|index| index.unique == unique) {
                let may = |held: &&IndexShape| {
                    // A unique one refuses rows, which no plain one says.
                    answers(shape, index, held) && (held.unique == unique || said.contains(held))
                };
                let one = held.indexes.iter().filter(may);
                said.extend(
                    one.min_by_key(|held| (!said.contains(held), held.columns.len(), &held.name)),
                );
            }
        }
    }
    let names = unsaid(&held.indexes, &said, |index| index.name.as_ref());
    left.extend(names.into_iter().map(Leftover::Index));

    let relations = shapes.iter().flat_map(|said| &said.foreign_keys);
    let said: Vec<_> = relations
        .filter_map(|key| {
            let serving = held.foreign_keys.iter().filter(|held| held.serves(key));
            serving.min_by_key(|held| (held.on_delete != key.on_delete, &held.name))
        })
        .collect();
    let names = unsaid(&held.foreign_keys, &said, |key| key.name.as_ref());
    left.extend(names.into_iter().map(Leftover::ForeignKey));
    left
}

/// The indexes a table of `entities` needs, its key's among them: each one they say, but one that
/// another does the work of, in the order they are built.
pub fn needed(entities: &[&'static EntityInfo]) -> Vec<IndexShape> {
    let shapes: Vec<_> = entities.iter().map(|of| TableShape::from(*of)).collect();
    let said = shapes.iter().flat_map(|shape| {
        let indexes = shape.indexes.iter();
        indexes.map(move |index| (shape, index))
    });
    let mut said: Vec<_> = said.collect();
    said.sort_by_key(|(_, index)| index.turn());
    let mut needed: Vec<IndexShape> = Vec::new();
    for (shape, index) in said {
        if !needed.iter().any(|held| answers(shape, index, held)) {
            needed.push(index.clone());
        }
    }
    needed
}

impl IndexShape {
    /// When it is built among others: a unique one first, then one of more columns, for each may do
    /// the work of those after it.
    pub fn turn(&self) -> (bool, Reverse<usize>) {
        (!self.unique, Reverse(self.columns.len()))
    }

    /// Whether it is the unique index of every row by `columns` alone.
    pub fn is_key(&self, columns: &[String]) -> bool {
        self.unique && self.live.is_none() && self.columns.iter().flatten().eq(columns)
    }
}

/// The names of `held` but those `said`, in order.
fn unsaid<T: PartialEq>(held: &[T], said: &[&T], name: fn(&T) -> Option<&String>) -> Vec<String> {
    let unsaid = held.iter().filter(|held| !said.contains(held));
    let mut names: Vec<_> = unsaid.filter_map(|held| name(held).cloned()).collect();
    names.sort_unstable();
    names
}
