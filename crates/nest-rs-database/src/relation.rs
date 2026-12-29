//! [`BelongsTo`] — the row of another entity a column points to, what a condition asks of it,
//! and what deleting it does.

use std::fmt;
use std::marker::PhantomData;

use crate::column_name::ColumnName;
use crate::condition::{Condition, Node};
use crate::engine_error::{EngineError, ErrorClass, Names};
use crate::entity::{ColumnInfo, Entity, EntityInfo};
use crate::soft_deletable::Erased;
use crate::value::{ColumnType, Scalar};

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
    note = "a relation's key has the type of the key it points to, or is an `Option` of it"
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

/// A relation of `E`, which a condition asks something of: `R` is what it points through.
pub struct Relation<E, R> {
    key: ColumnName,
    of: PhantomData<fn() -> (E, R)>,
}

impl<E, R> Relation<E, R> {
    /// The one through the column `key`, which `#[entity]` alone writes, having checked it.
    #[doc(hidden)]
    pub const fn __nestrs_named(key: &'static str) -> Self {
        Self {
            key: ColumnName::new(key),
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
        Condition::new(Node::Related(Box::new(Related {
            key: self.key,
            target: T::info,
            condition: condition.node,
        })))
    }
}

/// The row a column points to, and what is asked of it.
#[derive(Clone)]
pub(crate) struct Related {
    /// The column pointing to it.
    pub(crate) key: ColumnName,
    /// Its entity, whose key is one column.
    pub(crate) target: fn() -> &'static EntityInfo,
    pub(crate) condition: Node,
}

/// Its entity is compared by what it is: two addresses may be one function's.
impl PartialEq for Related {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            key,
            target,
            condition,
        } = other;
        self.key == *key && (self.target)().id == target().id && self.condition == *condition
    }
}

/// What deleting a row does to the rows that point to it, whether it is erased or a soft delete
/// stamps it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDelete {
    /// They are deleted as it is, and given back with it.
    Cascade,
    /// Their key is emptied, for good.
    SetNull,
    /// It is refused while a live one points to it, but one the same soft delete takes. Erased, it
    /// is refused while any does, but one its server's cascades had reached as it asked: they may
    /// have been about to reach another.
    Restrict,
}

impl OnDelete {
    /// As a relation says it.
    pub(crate) fn said(self) -> &'static str {
        match self {
            Self::Cascade => "cascade",
            Self::SetNull => "set_null",
            Self::Restrict => "restrict",
        }
    }
}

/// The database's words for it.
impl fmt::Display for OnDelete {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SetNull => "set null",
            Self::Cascade | Self::Restrict => self.said(),
        })
    }
}

/// [`OnDelete::Cascade`], from an entity whose deleted rows are gone, once those of the one it
/// points to are known to be.
pub const fn cascade<R: Pointing<To: Erased>>() -> OnDelete {
    OnDelete::Cascade
}

/// [`OnDelete::SetNull`], once a key of type `K` is known to be one that may be null.
pub const fn set_null<K: Emptied>() -> OnDelete {
    OnDelete::SetNull
}

/// A key that may be null.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is never null, and `on_delete = set_null` empties it",
    label = "a key that is never null",
    note = "make the key an `Option`, or say `cascade` or `restrict`"
)]
pub trait Emptied {}

impl<T: Scalar> Emptied for Option<T> {}

/// What an entity says of one relation.
#[derive(Debug)]
pub struct RelationInfo {
    /// The place of its key among the entity's columns.
    pub key: usize,
    /// What it points to: asked for, since two entities may point to each other.
    pub target: fn() -> &'static EntityInfo,
    /// What deleting the row it points to does.
    pub on_delete: OnDelete,
}

impl RelationInfo {
    /// The column of the row it points to that its key finds.
    pub fn found_by(&self) -> &'static ColumnInfo {
        let target = (self.target)();
        &target.columns[target.key[0]]
    }

    /// That a live row of `from`, the entity it is one of, points to one being deleted.
    pub fn held(&self, from: &EntityInfo) -> EngineError {
        let (table, key) = (&from.table, from.columns[self.key].name);
        let said = format!("a row of `{table}` points to it by `{key}`: delete that one first");
        self.broken(from, said)
    }

    /// That a row of `from` given back points to one that is deleted.
    pub fn dangling(&self, from: &EntityInfo) -> EngineError {
        let (table, key) = (&(self.target)().table, from.columns[self.key].name);
        let said = format!(
            "a row given back points by `{key}` to a deleted one of `{table}`: \
                            restore that one first"
        );
        self.broken(from, said)
    }

    /// That a write gives a row of `from` a key no live one is found by.
    pub fn missing(&self, from: &EntityInfo) -> EngineError {
        let (table, key) = (&(self.target)().table, from.columns[self.key].name);
        self.broken(from, format!("`{key}` points to no live row of `{table}`"))
    }

    fn broken(&self, from: &EntityInfo, said: String) -> EngineError {
        EngineError::met(ErrorClass::ForeignKeyViolation, said).naming(Names {
            constraint: None,
            table: Some(from.table.to_string().into()),
            column: Some(from.columns[self.key].name.to_string().into()),
        })
    }
}
