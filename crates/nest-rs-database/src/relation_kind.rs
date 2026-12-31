//! [`RelationKind`] — how many rows of another entity a relation reaches: the one it points to, or
//! those that point to it.

use std::marker::PhantomData;

use crate::entity::Entity;
use crate::read_as::ReadAs;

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
    /// What it adds to a row, each it reaches being read as an `R`.
    type Added<R: Send + 'static>: Send + 'static;
    /// Whether it reaches as many rows as there are.
    const MANY: bool;

    /// What it adds to a row, `read` saying how each it reaches is.
    fn added<R: Send + 'static>(read: ReadAs<R>) -> ReadAs<Self::Added<R>>;
}

macro_rules! kinds {
    ($($kind:ident $many:literal $added:ident $reads:ident),+) => {$(
        impl<T: Entity> RelationKind for $kind<T> {
            type To = T;
            type Added<R: Send + 'static> = $added<R>;
            const MANY: bool = $many;

            fn added<R: Send + 'static>(read: ReadAs<R>) -> ReadAs<$added<R>> {
                ReadAs::built(move |row| row.$reads(&read))
            }
        }
    )+};
}

kinds!(BelongsTo false Option one, HasOne false Option one, HasMany true Vec many);

/// A relation to many rows, which an order and a bound are said of.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is one row, never a list",
    note = "`order_by`, `limit` and `offset` are a `HasMany`'s; the order of a `HasOne` is said where it is declared",
    note = "a value of the one row is `.select(Author::name)`, and whether there is one `.exists()`"
)]
pub trait ToMany: RelationKind {}

impl<T: Entity> ToMany for HasMany<T> {}

/// A relation to one row at most, which a value is read off.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` reaches several rows, and `select` reads a value off one",
    label = "reaches several rows",
    note = "what they add up to is a value, `.count()` or `.aggregate(Post::votes.max())`; the first of them in an order is a `HasOne`, which says it where it is declared, `#[relation(order_by = Post::created_at.desc())]`"
)]
pub trait ToOne: RelationKind {}

impl<T: Entity> ToOne for BelongsTo<T> {}

impl<T: Entity> ToOne for HasOne<T> {}
