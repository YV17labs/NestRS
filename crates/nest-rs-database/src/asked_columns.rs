//! [`AskedColumns`] — which columns a statement asks of the rows it reads.

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::criteria::Criteria;
use crate::entity::{Entity, EntityInfo};
use crate::relation::Relation;
use crate::relation_kind::RelationKind;

/// The columns a statement asks of its rows, to find, order, group or compute by, those of each
/// entity once: what they hold is told by which rows it answers.
#[derive(Default)]
pub struct AskedColumns(Vec<(&'static EntityInfo, Vec<ColumnName>)>);

impl AskedColumns {
    /// Those `asked` asks of the rows of `entity`, and of those its relations reach.
    pub fn of(entity: &'static EntityInfo, asked: &Criteria) -> Self {
        Self::default().asking(entity, asked)
    }

    /// And those `asked` asks of the rows of `entity`.
    pub fn asking(mut self, entity: &'static EntityInfo, asked: &Criteria) -> Self {
        asked.asks(entity, &mut self);
        self
    }

    /// Those `relation` goes by, and what it asks of the rows it reaches.
    pub fn through<E: Entity, K: RelationKind, R: 'static>(relation: &Relation<E, K, R>) -> Self {
        let mut columns = Self::default();
        relation.clone().related().asks(E::info(), &mut columns);
        columns
    }

    /// And those `changes` computes a value of `entity` from.
    pub fn and(mut self, entity: &'static EntityInfo, changes: &Changeset) -> Self {
        changes.asks(entity, &mut self);
        self
    }

    pub(crate) fn add(&mut self, entity: &'static EntityInfo, column: ColumnName) {
        match self.0.iter_mut().find(|(of, _)| of.id == entity.id) {
            Some((_, columns)) if columns.contains(&column) => {}
            Some((_, columns)) => columns.push(column),
            None => self.0.push((entity, vec![column])),
        }
    }

    /// And those of `entity` that `text`, SQL an app wrote, names by hand: each word of it that is
    /// one's name, whatever its case and between quotes or not.
    pub(crate) fn named(&mut self, entity: &'static EntityInfo, text: &str) {
        for word in words(text) {
            let mut columns = entity.columns.iter().map(|column| column.name);
            if let Some(column) = columns.find(|name| name.reads_as(word)) {
                self.add(entity, column);
            }
        }
    }

    /// Whether it asks for none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each entity it asks some of, and which.
    pub fn by_entity(&self) -> impl Iterator<Item = (&'static EntityInfo, &[ColumnName])> {
        self.0.iter().map(|(entity, columns)| (*entity, &**columns))
    }

    /// Whether it asks for a column of `entity` that is none of its key's.
    pub fn past_key(&self, entity: &EntityInfo) -> bool {
        let mut asked = self.by_entity().filter(|(of, _)| of.id == entity.id);
        asked.any(|(_, columns)| !columns.iter().all(|column| entity.is_of_key(*column)))
    }
}

/// Each word of `text`, SQL an app wrote.
pub(crate) fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|letter: char| letter.is_ascii() && !letter.is_ascii_alphanumeric() && letter != '_')
}
