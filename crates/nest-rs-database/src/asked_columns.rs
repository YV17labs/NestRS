//! [`AskedColumns`] — which columns a statement asks of the rows it reads.

use std::{iter, mem};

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
    /// The rows what is said now stands among, the nearest last.
    around: Vec<Around>,
    /// Whether what is said now is asked of everyone's rows, which tells no caller of theirs.
    everyones: bool,
}

/// The rows of an entity that what is said stands among.
#[derive(Clone, Copy)]
struct Around {
    entity: &'static EntityInfo,
    everyones: bool,
    /// Whether they are read beside the row it is said of, which a lock reads apart.
    joined: bool,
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
        self.around.extend(joined.into_iter().map(|entity| Around {
            entity,
            everyones,
            joined: true,
        }));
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
        self.around.push(Around {
            entity,
            everyones,
            joined: false,
        });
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
    /// whatever its case and between quotes or not, of the nearest row that has one, as SQL reads it,
    /// and of each joined to that one or nearer.
    pub(crate) fn named(&mut self, text: &str) {
        for word in words(text) {
            for place in (0..self.around.len()).rev() {
                let around = self.around[place];
                let mut columns = around.entity.columns.iter().map(|column| column.name);
                let Some(column) = columns.find(|name| name.reads_as(word)) else {
                    continue;
                };
                if !around.everyones {
                    self.add_of_caller(around.entity, column);
                }
                if !around.joined {
                    break;
                }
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

/// Each name in `text`, SQL an app wrote: what stands between single quotes holds none, nor is one the
/// type a `::` turns a value into.
pub(crate) fn words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    iter::from_fn(move || {
        loop {
            if let Some(quoted) = rest.strip_prefix('\'') {
                rest = quoted.split_once('\'').map_or("", |(_, after)| after);
            } else if let Some(typed) = rest.strip_prefix("::") {
                let typed = typed.trim_start();
                rest = name(typed).map_or(typed, |(_, after)| after);
            } else if let Some((name, after)) = name(rest) {
                rest = after;
                return Some(name);
            } else {
                let mut letters = rest.chars();
                letters.next()?;
                rest = letters.as_str();
            }
        }
    })
}

/// The name `text` starts with, out of its quotes, and what follows it.
fn name(text: &str) -> Option<(&str, &str)> {
    if let Some(quoted) = text.strip_prefix('"') {
        return quoted.split_once('"');
    }
    let starts = |letter: char| letter == '_' || letter.is_ascii_alphabetic() || !letter.is_ascii();
    let end = text.find(|letter| !starts(letter) && !letter.is_ascii_digit());
    let named = text.starts_with(starts);
    named.then(|| text.split_at(end.unwrap_or(text.len())))
}
