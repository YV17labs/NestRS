//! [`RowWith`] — a row and what a select adds to it, one member after the other.

use crate::criteria::Criteria;
use crate::entity::Entity;
use crate::read_as::ReadAs;
use crate::relation::{Related, Relation};
use crate::relation_kind::BelongsTo;

/// A row an `N` is added to: the tuple of both, or the tuple it was, one member longer.
#[diagnostic::on_unimplemented(
    message = "nothing more can be added to a `{Self}`",
    label = "one member too many, or on rows that take none",
    note = "a row takes eight members: read a ninth with a second select"
)]
pub trait RowWith<N> {
    /// The two of them.
    type Row: Send + 'static;

    /// The row, and `next` after it.
    fn with(self, next: N) -> Self::Row;
}

macro_rules! lengthened {
    ($(($($member:ident)+)),+) => {$(
        impl<$($member: Send + 'static,)+ Next: Send + 'static> RowWith<Next> for ($($member,)+) {
            type Row = ($($member,)+ Next);

            #[allow(non_snake_case, reason = "each member goes by the name of its type")]
            fn with(self, next: Next) -> Self::Row {
                let ($($member,)+) = self;
                ($($member,)+ next)
            }
        }
    )+};
}

lengthened!(
    (A B), (A B C), (A B C D), (A B C D E), (A B C D E F), (A B C D E F G), (A B C D E F G H)
);

/// What `with` takes.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` adds nothing to a row",
    label = "adds nothing here",
    note = "`with` takes a relation, `User::posts`"
)]
pub trait Adds {
    /// The entity whose rows it is added to.
    type Of;
    /// What it adds to each.
    type Added: Send + 'static;

    /// What is asked for it, and how the answer is read.
    fn added(self) -> Added<Self::Added>;
}

/// What a select asks to add a `T` to each of its rows, and how it reads it.
pub struct Added<T> {
    related: Related,
    read: ReadAs<T>,
}

impl<E: Entity, T: Entity, R: Send + 'static> Adds for Relation<E, BelongsTo<T>, R> {
    type Of = E;
    type Added = Option<R>;

    fn added(self) -> Added<Self::Added> {
        let (related, read) = self.parted();
        let read = ReadAs::built(move |row| row.one(&read));
        Added { related, read }
    }
}

/// What is added to an `R`. Said of what is added, or rustc would answer at the call that `with` has
/// unsatisfied bounds.
pub trait Lengthens<R>: Adds {
    /// An `R`, one member longer.
    type Row: Send + 'static;

    /// Add it to what `asked` asks for, and to what `read` reads.
    fn lengthen(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row>;
}

impl<M: Adds, R: RowWith<M::Added> + 'static> Lengthens<R> for M {
    type Row = R::Row;

    fn lengthen(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row> {
        let Added {
            related,
            read: next,
        } = self.added();
        asked.with.push(related);
        read.then(next)
    }
}

/// The entity the rows at hand are of.
#[diagnostic::on_unimplemented(
    message = "this belongs to `{Self}`, and the rows it is added to are `{E}`",
    label = "declared by `{Self}`, not by `{E}`",
    note = "a relation is added to rows of the entity that declares it: `User::posts` to users, `Post::tags` inside it, `User::posts.with(Post::tags)`"
)]
pub trait Is<E> {}

impl<E> Is<E> for E {}
