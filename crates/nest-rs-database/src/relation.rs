//! [`Relation`] — the rows of another entity one of its own reaches, and what a condition asks of
//! them.

use std::marker::PhantomData;

use crate::column::Column;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node};
use crate::criteria::Criteria;
use crate::entity::{Entity, EntityInfo};
use crate::order::{NullsSaid, OrderBy};
use crate::relation_kind::{RelationKind, ToMany};
use crate::row_count::RowCount;
use crate::value::ColumnType;

/// A key a column holding a `T` finds.
#[diagnostic::on_unimplemented(
    message = "this key holds a `{T}`, and the row it points to is found by a `{Self}`",
    label = "a key of another type",
    note = "a relation's key has the type of the column it points to, or is an `Option` of it"
)]
pub trait FoundBy<T> {}

impl<T> FoundBy<T> for T {}

/// The same, asked of the key.
#[diagnostic::on_unimplemented(
    message = "this key holds a `{Self}`, and the row it points to is found by a `{T}`",
    label = "a key of another type",
    note = "a relation's key has the type of the column it points to, or is an `Option` of it"
)]
pub trait Finds<T> {}

impl<T> Finds<T> for T {}

/// What `K` points to, once its key, a column of type `T`, is known to find it.
pub const fn target<K: RelationKind, T: ColumnType>() -> fn() -> &'static EntityInfo
where
    <K::To as Entity>::Key: FoundBy<T::Scalar>,
{
    pointing::<K>()
}

/// What `K` reaches, by a column of its own that [`pointed`] or [`found`] checks.
pub const fn pointing<K: RelationKind>() -> fn() -> &'static EntityInfo {
    <K::To as Entity>::info
}

/// The column `to` of what `K` points to, once its key, a column of type `T`, is known to find it.
pub const fn pointed<K: RelationKind, T: ColumnType, F: ColumnType>(
    to: Column<K::To, F>,
) -> ColumnName
where
    F::Scalar: FoundBy<T::Scalar>,
{
    to.name
}

/// The column `key` of what points here through `K`, once it is known to find a row by an `N`.
pub const fn found<K: RelationKind, N, F: ColumnType>(key: Column<K::To, F>) -> ColumnName
where
    F::Scalar: Finds<N>,
{
    key.name
}

/// A relation of `E`, which `K` says the kind of: a constant of the entity, never a field of a row.
///
/// Whatever asks for its rows, they are live, and ones their reader may read: any other is as one
/// that is not there.
pub struct Relation<E, K> {
    /// The column of `E` it goes by.
    near: ColumnName,
    /// The one it goes by of the entity it reaches: its key, where none is said.
    far: Option<ColumnName>,
    declared: Option<fn(&mut Criteria)>,
    asked: Criteria,
    of: PhantomData<fn() -> (E, K)>,
}

impl<E, K> Relation<E, K> {
    /// The one through the columns `near` and `far`, of whose rows `declared` asks more: `#[entity]`
    /// alone writes it, having checked them.
    #[doc(hidden)]
    pub const fn __nestrs_named(
        near: &'static str,
        far: Option<ColumnName>,
        declared: Option<fn(&mut Criteria)>,
    ) -> Self {
        Self {
            near: ColumnName::new(near),
            far,
            declared,
            asked: Criteria::new(),
            of: PhantomData,
        }
    }
}

impl<E, K> Clone for Relation<E, K> {
    fn clone(&self) -> Self {
        Self {
            asked: self.asked.clone(),
            ..*self
        }
    }
}

impl<E, K: RelationKind> Relation<E, K> {
    /// Of the rows it reaches, those that meet `condition` too.
    pub fn filter(mut self, condition: Condition<K::To>) -> Self {
        self.asked.filter(condition);
        self
    }

    /// Its rows in `order`, those it leaves equal in the orders after it, then in the one its
    /// declaration says, then by the key.
    pub fn order_by<N: NullsSaid>(mut self, order: OrderBy<K::To, N>) -> Self
    where
        K: ToMany,
    {
        self.asked.order_by(order);
        self
    }

    /// At most `limit` of its rows for each row they point to; `None` for all of them.
    pub fn limit(mut self, limit: impl RowCount) -> Self
    where
        K: ToMany,
    {
        self.asked.limit(limit.rows());
        self
    }

    /// Past the first `offset` of its rows for each row they point to; `None` for none skipped.
    pub fn offset(mut self, offset: impl RowCount) -> Self
    where
        K: ToMany,
    {
        self.asked.offset(offset.rows());
        self
    }

    /// The rows one of whose rows meets `condition`: a live one, which their reader may read. It is
    /// true or false of every row, one that reaches none having none.
    ///
    /// Of a relation that chooses its rows, by a bound or as the first in an order, those chosen are
    /// asked and no other: the author whose latest post is about Rust, and not one of whose posts is.
    ///
    /// A rule asks it of rows whosever they are, and, where it bars what it finds, under a denial
    /// or a `!`, of deleted ones too: deleting the row a denial names never lifts it. One that
    /// chooses its rows is refused there, since deleting the row it chose would choose another.
    pub fn has(&self, condition: Condition<K::To>) -> Condition<E> {
        let mut related = self.related();
        if related.asked.counts_off() {
            related.test = Some(condition.node);
        } else {
            related.asked.filter(condition);
        }
        Condition::new(Node::Related(Box::new(related)))
    }

    /// The rows it reaches one from, as [`has`](Self::has) says.
    pub fn exists(&self) -> Condition<E> {
        let mut related = self.related();
        related.asked.any();
        Condition::new(Node::Related(Box::new(related)))
    }

    /// What it goes by, and all it asks of the rows it reaches: what its declaration does, then what
    /// its use does.
    fn related(&self) -> Related {
        let mut asked = Criteria::new();
        if let Some(declared) = self.declared {
            declared(&mut asked);
        }
        let first = !K::MANY && asked.is_ordered();
        asked.at_use(self.asked.clone());
        if first {
            asked.one();
        }
        Related {
            near: self.near,
            far: self.far.unwrap_or_else(|| {
                let target = <K::To as Entity>::info();
                target.columns[target.key[0]].name
            }),
            target: <K::To as Entity>::info,
            asked,
            test: None,
        }
    }
}

/// The rows of another entity that hold what a row does, and what is asked of them.
#[derive(Clone)]
pub(crate) struct Related {
    /// The column of the row they are related to.
    pub(crate) near: ColumnName,
    /// The one of theirs that holds the same.
    pub(crate) far: ColumnName,
    pub(crate) target: fn() -> &'static EntityInfo,
    pub(crate) asked: Criteria,
    /// What is asked of those a bound of `asked` chose.
    pub(crate) test: Option<Node>,
}

impl Related {
    /// Whether asking them of a row may fail.
    pub(crate) fn can_fail(&self) -> bool {
        self.asked.can_fail() || self.test.as_ref().is_some_and(Node::can_fail)
    }
}

/// Its entity is compared by what it is: two addresses may be one function's.
impl PartialEq for Related {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            near,
            far,
            target,
            asked,
            test,
        } = other;
        let by = self.near == *near && self.far == *far && (self.target)().id == target().id;
        by && self.asked == *asked && self.test == *test
    }
}
