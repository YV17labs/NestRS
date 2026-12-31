//! [`UnionRow`] — what a row of a union holds.

use crate::value::Ordered;

/// What each side of a union answers: the rows of one entity, whole, a value, or a tuple of two to
/// eight, each of which two rows are told apart by, as the keys of a group are.
#[diagnostic::on_unimplemented(
    message = "a union answers no `{Self}`",
    label = "no row of a union",
    note = "a side answers the rows of one entity, whole, or values: `.select((Post::id, Post::title))`, or groups, `.group_by(Post::author_id)`; what a relation adds is read after, `Repo::<Post>::load(rows, Post::author)`"
)]
pub trait UnionRow: Send + 'static {}

/// A value, or one that may be null.
#[diagnostic::on_unimplemented(
    message = "a union tells no two rows apart by a `{Self}`",
    label = "no value of a union",
    note = "a value is one a group may be keyed by, or an `Option` of it: no row, relation, document, array or secret"
)]
pub trait UnionValue: Send + 'static {}

impl<T: Ordered + Send + 'static> UnionValue for T {}

impl<T: Ordered + Send + 'static> UnionValue for Option<T> {}

#[diagnostic::do_not_recommend]
impl<T: UnionValue> UnionRow for T {}

macro_rules! answered_together {
    ($(($($member:ident)+)),+) => {$(
        impl<$($member: UnionValue),+> UnionRow for ($($member,)+) {}
    )+};
}

answered_together!(
    (A B), (A B C), (A B C D), (A B C D E), (A B C D E F), (A B C D E F G), (A B C D E F G H)
);
