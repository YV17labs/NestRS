//! [`Link`] — a row to link, and what its link says; [`LinksOf`] — the links of one row, for a write.

use std::marker::PhantomData;

use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::{Node, Op};
use crate::criteria::Criteria;
use crate::engine_error::{EngineError, ErrorClass};
use crate::entity::{EntityInfo, KeyValue};
use crate::expression::Expr;
use crate::relation::Related;
use crate::settable::{Granted, Settable};
use crate::table::DELETED;
use crate::value::{Ordered, Value};

/// A row to link by a `BelongsToMany`, found by its key, and what its link, a row of `L`, says beside. A key
/// alone is one whose link says nothing more. `W` says whose write takes it, as `RepoInsert`'s does.
///
/// ```
/// use nest_rs_database::__private::{Granted, Link};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct PostTag {
///     #[column(key)]
///     post_id: i64,
///     #[column(key)]
///     tag_id: i64,
///     position: i32,
/// }
///
/// let links: [Link<i64, PostTag, Granted>; 2] = [Link::to(7).set(PostTag::position, 1), 9.into()];
/// ```
#[must_use = "it links nothing until a write takes it"]
pub struct Link<K, L, W = Granted> {
    to: K,
    said: Changeset,
    of: PhantomData<fn() -> (L, W)>,
}

impl<K, L, W> Link<K, L, W> {
    /// One to the row whose key is `to`.
    pub fn to(to: K) -> Self {
        Self {
            to,
            said: Changeset::default(),
            of: PhantomData,
        }
    }

    /// `what`, a column of the link or a group whole, becomes `value`, whatever was said of it before.
    pub fn set<V, S>(self, what: impl Settable<L, W, V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<L, W, V, S>, value: Option<V>) -> Self {
        self.said.set_if_some(what, value);
        self
    }
}

impl<K: Ordered, L, W> From<K> for Link<K, L, W> {
    fn from(to: K) -> Self {
        Self::to(to)
    }
}

const SAID: &str = "the relation says this column of each of its links: leave it out of the `Link`";

const UNSAID: &str = "each link holds it: say it, `Link::to(id).set(PostTag::position, 1)`";

const MORE: &str = "a relation is written through where it holds the other columns of its links' key to one value \
                    each, and asks nothing more: this one is read alone, link by one that asks nothing";

const BEFORE: &str = "a sync reads the links of a row once it holds it, and `repeatable read` shows those of before: \
                      run it under `read committed` or `serializable`";

/// The links by which a relation reaches rows from one, for a write of them.
#[derive(Clone)]
pub struct LinksOf {
    entity: &'static EntityInfo,
    /// Why they are read alone, where they are.
    unwritable: Option<EngineError>,
    /// What each says, whatever it links: the row it is of, then what the relation holds it to.
    each: Vec<(ColumnName, Value)>,
    /// The row it is of.
    row: Related,
    /// The one each points to.
    reached: Related,
}

impl LinksOf {
    /// Those of `entity` that say `each`, of `row` and pointing to `reached`, `alone` where the relation asks
    /// nothing more.
    pub(crate) fn new(
        entity: &'static EntityInfo,
        each: Vec<(ColumnName, Value)>,
        (row, reached): (Related, Related),
        alone: bool,
    ) -> Self {
        let mut links = Self {
            entity,
            unwritable: None,
            each,
            row,
            reached,
        };
        let key = links.key();
        links.unwritable = match alone && entity.is_unique(&key) {
            true => None,
            // Of the two that link, which several links never hold alike, one is unique alone.
            false if alone && key.len() == 2 && entity.tells_apart(&key) => {
                Some(entity.unique_by_one(&key))
            }
            false => Some(EngineError::met(ErrorClass::Unwritable, MORE)),
        };
        links
    }

    /// The columns that tell each from another, that of the row it points to being the last.
    pub fn key(&self) -> Vec<ColumnName> {
        let each = self.each.iter().map(|(column, _)| *column);
        each.chain([self.to()]).collect()
    }

    /// The column by which each points to the row it links.
    pub fn to(&self) -> ColumnName {
        self.reached.near
    }

    /// What each of `links` gives a new one.
    pub fn given<K: KeyValue, L, W>(
        &self,
        links: impl IntoIterator<Item = impl Into<Link<K, L, W>>>,
    ) -> Vec<Changeset> {
        let row = |Link { to, said, .. }: Link<K, L, W>| {
            let mut row = said;
            let to = to.into_values().into_iter().map(|to| (self.to(), to));
            for (column, value) in self.each.iter().cloned().chain(to) {
                let value = match row.gives(column) {
                    true => Value::Refused(value.sql(), SAID),
                    false => value,
                };
                row.fill(column, value);
            }
            let columns = self.entity.columns.iter();
            for column in columns.filter(|column| column.given && !column.nullable) {
                if !row.gives(column.name) {
                    row.fill(column.name, Value::Refused(column.sql, UNSAID));
                }
            }
            if let Some(deleted) = self.entity.deleted_at.map(|at| &self.entity.columns[at])
                && row
                    .whole(deleted.name)
                    .is_some_and(|at| !matches!(at, Expr::Value(Value::Null(_))))
            {
                row.fill(deleted.name, Value::Refused(deleted.sql, DELETED));
            }
            row
        };
        links.into_iter().map(Into::into).map(row).collect()
    }

    /// Refuse a relation that is read alone, whatever is linked by it.
    pub fn writable(&self) -> Result<(), EngineError> {
        self.unwritable.clone().map_or(Ok(()), Err)
    }

    /// That a sync would read them as they stood before it held their row.
    pub fn read_before(&self) -> EngineError {
        EngineError::met(ErrorClass::Refused, BEFORE)
    }

    /// That the row each is of is not there, as the key to it says so.
    pub fn missing(&self) -> Option<EngineError> {
        let near = self.entity.place(self.row.near);
        let by = self.entity.relations.iter().find(|by| by.key == near)?;
        Some(by.missing(self.entity))
    }

    /// The row each is of.
    pub fn row(&self) -> Criteria {
        let mut found = Criteria::new();
        let id = self.each.iter().map(|(_, id)| id.clone()).next();
        found
            .conditions
            .extend(id.map(|id| holds(self.row.far, id)));
        found
    }

    /// Those to the rows whose keys are `to`.
    pub fn found(&self, to: Vec<Value>) -> Criteria {
        let mut found = self.of_row();
        found.conditions.push(self.among(to));
        found
    }

    /// The same where their writer reads the row at either end, taken as a sync does, so that the two wait
    /// in turn.
    pub fn found_between(&self, to: Vec<Value>) -> Criteria {
        let mut found = self.found(to);
        let ends = [&self.row, &self.reached];
        let ends = ends.map(|end| Node::Related(Box::new(end.clone())));
        found.conditions.extend(ends);
        found.taken_by_key(self.entity);
        found
    }

    /// Each whose row its writer reads, and any to the rows whose keys are `to`.
    pub fn standing(&self, to: Vec<Value>) -> Criteria {
        let mut found = self.of_row();
        let read = Node::Related(Box::new(self.reached.clone()));
        found.conditions.push(Node::any([read, self.among(to)]));
        found
    }

    fn of_row(&self) -> Criteria {
        let mut found = Criteria::new();
        let each = self.each.iter().cloned();
        found
            .conditions
            .extend(each.map(|(column, value)| holds(column, value)));
        found
    }

    fn among(&self, to: Vec<Value>) -> Node {
        Node::one_of(&self.entity.columns[self.entity.place(self.to())], to)
    }
}

fn holds(column: ColumnName, value: Value) -> Node {
    Node::compare(Expr::Column(column), Op::Eq, Expr::Value(value))
}
