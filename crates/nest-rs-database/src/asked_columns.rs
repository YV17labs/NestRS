//! [`AskedColumns`] — which columns a statement asks of the rows it reads.

use std::mem;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::criteria::Criteria;
use crate::entity::{Entity, EntityInfo};
use crate::relation::Relation;
use crate::relation_kind::RelationKind;
use crate::subquery::Subquery;

/// The columns a statement asks of the rows its caller reaches, to find, order, group or compute by,
/// those of each entity once: what they hold is told by which rows it answers.
#[derive(Default)]
pub struct AskedColumns {
    asked: Vec<(&'static EntityInfo, Vec<ColumnName>)>,
    /// The entities whose rows what is said now stands among, the nearest last, and whether these are
    /// everyone's.
    around: Vec<(&'static EntityInfo, bool)>,
    /// Whether what is said now is asked of everyone's rows, which tells no caller of theirs.
    everyones: bool,
}

impl AskedColumns {
    /// Those `asked` asks of the rows of `entity`, and of those its relations reach.
    pub fn of(entity: &'static EntityInfo, asked: &Criteria) -> Self {
        Self::default().asking(entity, asked)
    }

    /// Those of a statement of everyone's rows: what its selects of a caller's ask, and nothing else.
    pub fn of_everyones() -> Self {
        Self {
            everyones: true,
            ..Self::default()
        }
    }

    /// And those `asked` asks of the rows of `entity`.
    pub fn asking(mut self, entity: &'static EntityInfo, asked: &Criteria) -> Self {
        self.reached(entity, |columns| asked.asks(entity, columns));
        self
    }

    /// And those `relation` goes by, and what it asks of the rows it reaches.
    pub fn through<E: Entity, K: RelationKind, R: 'static>(
        mut self,
        relation: &Relation<E, K, R>,
    ) -> Self {
        relation.clone().parted().0.asks(E::info(), &mut self);
        self
    }

    /// And those `changes` computes a value of `entity` from.
    pub fn and(mut self, entity: &'static EntityInfo, changes: &Changeset) -> Self {
        self.reached(entity, |columns| changes.asks(entity, columns));
        self
    }

    /// And those `side` asks of its caller's rows, as does the `union` it is a side of.
    pub fn of_side(mut self, side: &Subquery, union: &Criteria) -> Self {
        side.asks_with(union, &mut self);
        self
    }

    /// And those `asks` says of the rows of `entity`, a caller's where `caller`, or else everyone's.
    pub(crate) fn asked_of(
        &mut self,
        entity: &'static EntityInfo,
        caller: bool,
        asks: impl FnOnce(&mut Self),
    ) {
        if caller {
            self.columns(entity);
        }
        self.within(entity, !caller, asks);
    }

    /// And those `asks` says of the rows of `entity`, which are whose those around them are.
    pub(crate) fn reached(&mut self, entity: &'static EntityInfo, asks: impl FnOnce(&mut Self)) {
        self.within(entity, self.everyones, asks);
    }

    /// And those `asks` says, beside whose row its statement reads one of each of `joined`.
    pub(crate) fn beside(
        &mut self,
        joined: Vec<&'static EntityInfo>,
        asks: impl FnOnce(&mut Self),
    ) {
        let (around, everyones) = (self.around.len(), self.everyones);
        let joined = joined.into_iter().map(|entity| (entity, everyones));
        self.around.extend(joined);
        asks(self);
        self.around.truncate(around);
    }

    fn within(
        &mut self,
        entity: &'static EntityInfo,
        everyones: bool,
        asks: impl FnOnce(&mut Self),
    ) {
        let around = mem::replace(&mut self.everyones, everyones);
        self.around.push((entity, everyones));
        asks(self);
        self.around.pop();
        self.everyones = around;
    }

    pub(crate) fn add(&mut self, entity: &'static EntityInfo, column: ColumnName) {
        if !self.everyones {
            self.add_of_caller(entity, column);
        }
    }

    fn add_of_caller(&mut self, entity: &'static EntityInfo, column: ColumnName) {
        let columns = self.columns(entity);
        if !columns.contains(&column) {
            columns.push(column);
        }
    }

    /// Those it asks of its caller's rows of `entity`, whom it asks for from here on.
    fn columns(&mut self, entity: &'static EntityInfo) -> &mut Vec<ColumnName> {
        let found = self.asked.iter().position(|(of, _)| of.id == entity.id);
        let place = found.unwrap_or_else(|| {
            self.asked.push((entity, Vec::new()));
            self.asked.len() - 1
        });
        &mut self.asked[place].1
    }

    /// And those that `text`, SQL an app wrote, names by hand: each word of it that is one's name,
    /// whatever its case and between quotes or not, of the nearest row that has one, as SQL reads it.
    pub(crate) fn named(&mut self, text: &str) {
        for word in words(text) {
            let found = self.around.iter().rev().find_map(|(entity, everyones)| {
                let mut columns = entity.columns.iter().map(|column| column.name);
                Some((
                    *entity,
                    *everyones,
                    columns.find(|name| name.reads_as(word))?,
                ))
            });
            if let Some((entity, false, column)) = found {
                self.add_of_caller(entity, column);
            }
        }
    }

    /// Each entity it asks some of, or a caller's rows of, and which.
    pub fn by_entity(&self) -> impl Iterator<Item = (&'static EntityInfo, &[ColumnName])> {
        self.asked
            .iter()
            .map(|(entity, columns)| (*entity, &**columns))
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
