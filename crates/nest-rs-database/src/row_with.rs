//! [`RowWith`] — a row and what a select adds to it, one member after the other.

use crate::condition::Condition;
use crate::criteria::{Criteria, Member};
use crate::entity::Entity;
use crate::expression::Expression;
use crate::read_as::ReadAs;
use crate::relation::Relation;
use crate::relation_kind::{BelongsToMany, ByLink, ByRow, RelationKind};
use crate::selectable::{Answered, Selectable};
use crate::subject::Subject;
use crate::value::ColumnType;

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

#[diagnostic::do_not_recommend]
impl<T: ColumnType, Next: Send + 'static> RowWith<Next> for T {
    type Row = (T, Next);

    fn with(self, next: Next) -> Self::Row {
        (self, next)
    }
}

/// What `with` takes, on rows of `E`.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` adds nothing to rows of `{E}`",
    label = "adds nothing here",
    note = "`with` takes a relation `{E}` declares, or what an `expression!` computes of its rows: a row holds its own columns already, which `select` chooses among"
)]
pub trait Adds<E> {
    /// What it adds to each.
    type Added: Send + 'static;

    /// Ask for it in `asked`, and say how the answer is read.
    fn added(self, asked: &mut Criteria) -> ReadAs<Self::Added>;
}

impl<E: Entity, K: RelationKind, R: Send + 'static> Adds<E> for Relation<E, K, R> {
    type Added = K::Added<R>;

    fn added(self, asked: &mut Criteria) -> ReadAs<Self::Added> {
        let (related, read) = self.parted();
        asked.members.push(Member::Related(Box::new(related)));
        K::added(read)
    }
}

impl<E, T: ColumnType> Adds<E> for Expression<E, T> {
    type Added = Answered<T>;

    fn added(self, asked: &mut Criteria) -> ReadAs<Self::Added> {
        asked.answer(self.into())
    }
}

impl<E> Adds<E> for Condition<E> {
    type Added = bool;

    fn added(self, asked: &mut Criteria) -> ReadAs<Self::Added> {
        self.chosen(asked)
    }
}

/// What is added to an `R`, read of a row of `E`. Said of what is added, or rustc would answer at the
/// call that `with` has unsatisfied bounds.
pub trait Lengthens<E, R>: Adds<E> {
    /// An `R`, one member longer.
    type Row: Send + 'static;

    /// Add it to what `asked` asks for, and to what `read` reads.
    fn lengthen(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row>;
}

impl<E, M: Adds<E>, R: RowWith<M::Added> + 'static> Lengthens<E, R> for M {
    type Row = R::Row;

    fn lengthen(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row> {
        read.then(self.added(asked))
    }
}

/// What is added to an `R`, read of a row that a relation of kind `K` reaches: what is added to a row of its
/// entity, or the link to it. `By` says which, and is never written.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` adds nothing to the rows a `{K}` reaches",
    label = "adds nothing here",
    note = "`with` takes a relation the entity it reaches declares, what an `expression!` computes of its rows, or the link of a `BelongsToMany` by its name, `Post::tags.with(PostTag)`"
)]
pub trait LengthensRelated<K, R, By> {
    /// An `R`, one member longer.
    type Row: Send + 'static;

    /// Add it to what `asked` asks for, and to what `read` reads.
    fn lengthen(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row>;
}

impl<K: RelationKind, R, M: Lengthens<K::To, R>> LengthensRelated<K, R, ByRow> for M {
    type Row = M::Row;

    fn lengthen(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row> {
        Lengthens::lengthen(self, read, asked)
    }
}

impl<T: Entity, L: Entity, R: RowWith<L> + 'static> LengthensRelated<BelongsToMany<T, L>, R, ByLink>
    for Subject<L>
{
    type Row = R::Row;

    fn lengthen(self, read: ReadAs<R>, _: &mut Criteria) -> ReadAs<Self::Row> {
        read.then(ReadAs::new(|row| row.link()))
    }
}
