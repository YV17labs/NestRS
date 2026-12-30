//! [`RelationKind`] — how many rows of another entity a relation reaches: the one it points to, or
//! those that point to it.

use std::marker::PhantomData;

use crate::entity::Entity;

/// The field of an entity that points to a row of `T`, through a column of its own.
pub struct BelongsTo<T>(PhantomData<fn() -> T>);

/// The field of an entity to a row of which one of `T` points: where it has an order, the first in
/// it of those that do.
pub struct HasOne<T>(PhantomData<fn() -> T>);

/// The field of an entity to a row of which rows of `T` point.
pub struct HasMany<T>(PhantomData<fn() -> T>);

/// What the field of a relation is.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no relation",
    note = "the field of a relation is a `BelongsTo` of the entity it points to, or a `HasMany` or a `HasOne` of the one that points here"
)]
pub trait RelationKind: 'static {
    /// The entity it reaches.
    type To: Entity;
    /// Whether it reaches as many rows as there are.
    const MANY: bool;
}

macro_rules! kinds {
    ($($kind:ident $many:literal),+) => {$(
        impl<T: Entity> RelationKind for $kind<T> {
            type To = T;
            const MANY: bool = $many;
        }
    )+};
}

kinds!(BelongsTo false, HasOne false, HasMany true);

/// A relation to many rows, which an order and a bound are said of.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is one row, never a list",
    note = "`order_by`, `limit` and `offset` are a `HasMany`'s; the order of a `HasOne` is said where it is declared"
)]
pub trait ToMany: RelationKind {}

impl<T: Entity> ToMany for HasMany<T> {}
