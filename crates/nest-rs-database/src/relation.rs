//! [`BelongsTo`] — the row of another entity a column points to, and what a condition asks of it.

use std::marker::PhantomData;

use crate::column::Column;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node};
use crate::entity::{Entity, EntityInfo};
use crate::value::ColumnType;

/// The field of an entity that points to a row of `T`, through a column of its own.
pub struct BelongsTo<T>(PhantomData<fn() -> T>);

/// What points to a row of an entity.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no relation",
    note = "the field of a relation is a `BelongsTo` of the entity it points to"
)]
pub trait Pointing {
    /// The entity it points to.
    type To: Entity;
}

impl<T: Entity> Pointing for BelongsTo<T> {
    type To = T;
}

/// A key a column holding a `T` finds.
#[diagnostic::on_unimplemented(
    message = "this key holds a `{T}`, and the row it points to is found by a `{Self}`",
    label = "a key of another type",
    note = "a relation's key has the type of the column it points to, or is an `Option` of it"
)]
pub trait FoundBy<T> {}

impl<T> FoundBy<T> for T {}

/// What `R` points to, once its key, a column of type `K`, is known to find it.
pub const fn target<R: Pointing, K: ColumnType>() -> fn() -> &'static EntityInfo
where
    <R::To as Entity>::Key: FoundBy<K::Scalar>,
{
    <R::To as Entity>::info
}

/// The same, its key finding a column of its own, which [`pointed`] checks.
pub const fn pointing<R: Pointing>() -> fn() -> &'static EntityInfo {
    <R::To as Entity>::info
}

/// The column `to` of what `R` points to, once its key, a column of type `K`, is known to find it.
pub const fn pointed<R: Pointing, K: ColumnType, T: ColumnType>(to: Column<R::To, T>) -> ColumnName
where
    T::Scalar: FoundBy<K::Scalar>,
{
    to.name
}

/// A relation of `E`, which a condition asks something of: `R` is what it points through.
pub struct Relation<E, R> {
    key: ColumnName,
    /// The column it finds, where that is not the key of what it points to.
    to: Option<ColumnName>,
    of: PhantomData<fn() -> (E, R)>,
}

impl<E, R> Relation<E, R> {
    /// The one through the column `key`, which finds the column `to`: `#[entity]` alone writes it,
    /// having checked them.
    #[doc(hidden)]
    pub const fn __nestrs_named(key: &'static str, to: Option<ColumnName>) -> Self {
        Self {
            key: ColumnName::new(key),
            to,
            of: PhantomData,
        }
    }
}

impl<E, R> Clone for Relation<E, R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E, R> Copy for Relation<E, R> {}

impl<E, T: Entity> Relation<E, BelongsTo<T>> {
    /// The rows that point to one of `T` meeting `condition`: a live one, which their reader may
    /// read. It is true or false of every row, one that points to none having none.
    ///
    /// A rule asks it of rows whosever they are, and, where it bars what it finds, under a denial
    /// or a `!`, of deleted ones too: deleting the row a denial names never lifts it.
    pub fn has(self, condition: Condition<T>) -> Condition<E> {
        let target = T::info();
        let to = || target.columns[target.key[0]].name;
        Condition::new(Node::Related(Box::new(Related {
            near: self.key,
            far: self.to.unwrap_or_else(to),
            target: T::info,
            condition: condition.node,
        })))
    }
}

/// The row a column points to, and what is asked of it.
#[derive(Clone)]
pub(crate) struct Related {
    /// The column pointing to it.
    pub(crate) near: ColumnName,
    /// The one of its own that holds the same.
    pub(crate) far: ColumnName,
    pub(crate) target: fn() -> &'static EntityInfo,
    pub(crate) condition: Node,
}

/// Its entity is compared by what it is: two addresses may be one function's.
impl PartialEq for Related {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            near,
            far,
            target,
            condition,
        } = other;
        let by = self.near == *near && self.far == *far;
        by && (self.target)().id == target().id && self.condition == *condition
    }
}
