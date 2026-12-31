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

/// The field of an entity to the rows of `T` that it is linked to, each by a row of `L`, which points to
/// one of either.
///
/// `L` is an entity like any other, with a tenant, rules and columns of its own: a row is reached where its
/// reader may read the link and the row both. Its key, or a unique index, holds one link for each pair.
///
/// ```
/// use nest_rs_database::__private::{BelongsTo, BelongsToMany};
/// use nest_rs_orm::__private::{Repo, RepoError};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     #[relation(order_by = PostTag::position.asc())]
///     tags: BelongsToMany<Tag, PostTag>,
/// }
///
/// #[entity]
/// struct Tag {
///     id: i64,
///     name: String,
/// }
///
/// #[entity]
/// struct PostTag {
///     #[column(key)]
///     post_id: i64,
///     #[relation(on_delete = cascade)]
///     post: BelongsTo<Post>,
///     #[column(key)]
///     tag_id: i64,
///     #[relation(on_delete = cascade)]
///     tag: BelongsTo<Tag>,
///     position: i32,
/// }
///
/// # async fn read() -> Result<(), RepoError> {
/// let rust = Repo::<Post>::unscoped().filter(Post::tags.has(Tag::name.eq("rust")));
/// // Each with its tags, and what links them.
/// let posts: Vec<(Post, Vec<(Tag, PostTag)>)> = rust.with(Post::tags.with(PostTag)).all().await?;
/// # Ok(())
/// # }
/// ```
pub struct BelongsToMany<T, L>(PhantomData<fn() -> (T, L)>);

/// What the field of a relation is.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no relation",
    note = "the field of a relation is a `BelongsTo` of the entity it points to, a `HasMany` or a `HasOne` of the one that points here, or a `BelongsToMany` of one that a third links to it"
)]
pub trait RelationKind: 'static {
    /// The entity it reaches.
    type To: Entity;
    /// The one whose rows it finds: the same, or the link to it.
    type Found: Entity;
    /// What it adds to a row, each it reaches being read as an `R`.
    type Added<R: Send + 'static>: Default + Send + 'static;
    /// Whether it reaches as many rows as there are.
    const MANY: bool;

    /// What it adds to a row, `read` saying how each it reaches is.
    fn added<R: Send + 'static>(read: ReadAs<R>) -> ReadAs<Self::Added<R>>;

    /// What it adds, each row being what `of` makes of it: one it makes nothing of is not there.
    fn each<R: Send + 'static, S: Send + 'static>(
        added: Self::Added<R>,
        of: impl FnMut(R) -> Option<S>,
    ) -> Self::Added<S>;
}

macro_rules! kinds {
    ($($kind:ident $many:literal $added:ident $reads:ident $taken:ident),+) => {$(
        impl<T: Entity> RelationKind for $kind<T> {
            type To = T;
            type Found = T;
            type Added<R: Send + 'static> = $added<R>;
            const MANY: bool = $many;

            fn added<R: Send + 'static>(read: ReadAs<R>) -> ReadAs<$added<R>> {
                ReadAs::built(move |row| row.$reads(&read))
            }

            fn each<R: Send + 'static, S: Send + 'static>(
                added: $added<R>,
                of: impl FnMut(R) -> Option<S>,
            ) -> $added<S> {
                added.into_iter().filter_map(of).$taken()
            }
        }
    )+};
}

kinds!(
    BelongsTo false Option one next,
    HasOne false Option one next,
    HasMany true Vec many collect
);

impl<T: Entity, L: Entity> RelationKind for BelongsToMany<T, L> {
    type To = T;
    type Found = L;
    type Added<R: Send + 'static> = Vec<R>;
    const MANY: bool = true;

    fn added<R: Send + 'static>(read: ReadAs<R>) -> ReadAs<Vec<R>> {
        let linked = ReadAs::built(move |row| row.linked::<L, R>(&read));
        ReadAs::built(move |row| row.many(&linked))
    }

    fn each<R: Send + 'static, S: Send + 'static>(
        added: Vec<R>,
        of: impl FnMut(R) -> Option<S>,
    ) -> Vec<S> {
        HasMany::<T>::each(added, of)
    }
}

/// A relation to many rows, which an order and a bound are said of.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is one row, never a list",
    note = "`order_by`, `limit` and `offset` are a `HasMany`'s; the order of a `HasOne` is said where it is declared",
    note = "a value of the one row is `.select(Author::name)`, and whether there is one `.exists()`"
)]
pub trait ToMany: RelationKind {}

impl<T: Entity> ToMany for HasMany<T> {}

impl<T: Entity, L: Entity> ToMany for BelongsToMany<T, L> {}

/// A relation to one row at most, which a value is read off.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` reaches several rows, and `select` reads a value off one",
    label = "reaches several rows",
    note = "what they add up to is a value, `.count()` or `.aggregate(Post::votes.max())`; the first of them in an order is a `HasOne`, which says it where it is declared, `#[relation(order_by = Post::created_at.desc())]`"
)]
pub trait ToOne: RelationKind {}

impl<T: Entity> ToOne for BelongsTo<T> {}

impl<T: Entity> ToOne for HasOne<T> {}

/// What a relation is asked goes by the rows it reaches.
pub struct ByRow;

/// What a relation is asked goes by the links to the rows it reaches.
pub struct ByLink;

/// What a relation is asked goes by an `X`: the entity it reaches, or the link to it. `By` says which, and
/// is never written.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is asked nothing of `{X}`",
    label = "of another entity",
    note = "what is asked of a relation goes by the entity it reaches, or by the link of a `BelongsToMany`"
)]
pub trait AskedBy<X, By>: RelationKind {
    /// Whether it is the link.
    const LINK: bool;
}

impl<T: Entity> AskedBy<T, ByRow> for BelongsTo<T> {
    const LINK: bool = false;
}

impl<T: Entity> AskedBy<T, ByRow> for HasOne<T> {
    const LINK: bool = false;
}

impl<T: Entity> AskedBy<T, ByRow> for HasMany<T> {
    const LINK: bool = false;
}

impl<T: Entity, L: Entity> AskedBy<T, ByRow> for BelongsToMany<T, L> {
    const LINK: bool = false;
}

impl<T: Entity, L: Entity> AskedBy<L, ByLink> for BelongsToMany<T, L> {
    const LINK: bool = true;
}
