//! [`BelongsTo`] — the row of another entity a column points to, and what deleting that
//! row does.

use std::fmt;
use std::marker::PhantomData;

use crate::entity::{Entity, EntityInfo};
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

/// What deleting a row does to the rows that point to it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDelete {
    /// They are deleted with it.
    Cascade,
    /// Their key is emptied.
    SetNull,
    /// It is refused while one points to it.
    Restrict,
}

/// The database's words for it.
impl fmt::Display for OnDelete {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cascade => "cascade",
            Self::SetNull => "set null",
            Self::Restrict => "restrict",
        })
    }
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
