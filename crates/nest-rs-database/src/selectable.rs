//! [`Selectable`] — the values a select answers in the place of its rows.

use crate::column::Column;
use crate::condition::Condition;
use crate::criteria::Criteria;
use crate::entity::Entity;
use crate::expression::Expression;
use crate::order::Nulls;
use crate::read_as::ReadAs;
use crate::row_reader::RowReader;
use crate::row_with::RowWith;
use crate::rows::Rows;
use crate::value::{ColumnType, Ordered};

/// What a column of type `T`, or a value computed as one, answers: an `Option` where it may hold a
/// null, or where what is computed of the rows is of none.
pub type Answered<T> = <<T as ColumnType>::OfNoRow as Nulls>::Of<<T as ColumnType>::Scalar>;

/// What `select` takes of the rows of `E`, and `aggregate` of them all, which are [`Rows`] of `E`.
///
/// [`Rows`]: crate::rows::Rows
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is no value of `{E}`",
    label = "no value of `{E}`",
    note = "`select` takes a column, an expression, or a tuple of up to eight of them; `aggregate` takes aggregates, `Order::total.sum()`"
)]
pub trait Selectable<E> {
    /// What it answers of each.
    type Value: Send + 'static;

    /// Ask for it in `asked`, and say how the answer is read.
    fn chosen(self, asked: &mut Criteria) -> ReadAs<Self::Value>;
}

impl<E, T: ColumnType> Selectable<E> for Column<E, T> {
    type Value = Answered<T>;

    fn chosen(self, asked: &mut Criteria) -> ReadAs<Self::Value> {
        asked.answer(self.into())
    }
}

impl<E, T: ColumnType> Selectable<E> for Expression<E, T> {
    type Value = Answered<T>;

    fn chosen(self, asked: &mut Criteria) -> ReadAs<Self::Value> {
        asked.answer(self.into())
    }
}

/// Whether each meets it, one of which it is unknown not doing: those `filter` keeps.
impl<E> Selectable<E> for Condition<E> {
    type Value = bool;

    fn chosen(self, asked: &mut Criteria) -> ReadAs<Self::Value> {
        asked.answer(self.met())
    }
}

/// What `group_by` takes of the rows of `E`.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is no key of a group of `{E}`",
    label = "no key of a group of `{E}`",
    note = "a key is a column, an expression, or a tuple of up to eight of them"
)]
pub trait Groupable<E>: Selectable<E> {}

impl<E, T: ColumnType<Scalar: Ordered>> Groupable<E> for Column<E, T> {}

impl<E, T: ColumnType<Scalar: Ordered>> Groupable<E> for Expression<E, T> {}

impl<E> Groupable<E> for Condition<E> {}

/// What a group of rows of `E` answers beside its keys and what was added to them, an `R`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is neither grouped nor aggregated",
    label = "a group holds several of them",
    note = "write `.sum()` or `.max()` of it, or add it to `.group_by(…)`",
    note = "a group is no row, and has no relation"
)]
pub trait Aggregated<E, R> {
    /// An `R`, one member longer: an `Option` where every row of a group may hold a null.
    type Row: Send + 'static;

    /// Add it to what `asked` asks for, and to what `read` reads.
    fn aggregated(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row>;
}

impl<E, T: ColumnType, R> Aggregated<E, R> for Expression<Rows<E>, T>
where
    R: RowWith<<T::Nulls as Nulls>::Of<T::Scalar>> + 'static,
{
    type Row = R::Row;

    fn aggregated(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row> {
        read.then(asked.answer(self.into()))
    }
}

impl<E, R: RowWith<bool> + 'static> Aggregated<E, R> for Condition<Rows<E>> {
    type Row = R::Row;

    fn aggregated(self, read: ReadAs<R>, asked: &mut Criteria) -> ReadAs<Self::Row> {
        read.then(asked.answer(self.met()))
    }
}

/// What an order of the groups of rows of `E` is said of.
#[diagnostic::on_unimplemented(
    message = "an order of `{Self}` puts nothing of `{E}` in order",
    label = "of another entity"
)]
pub trait Grouped<E> {
    /// Whether it is said of a row: a group holds several, so its keys alone put it in order.
    const ROW: bool;
}

impl<E: Entity> Grouped<E> for E {
    const ROW: bool = true;
}

impl<E: Entity> Grouped<E> for Rows<E> {
    const ROW: bool = false;
}

macro_rules! selected_together {
    ($(($($member:ident)+)),+) => {$(
        impl<Of, $($member: Selectable<Of>),+> Selectable<Of> for ($($member,)+) {
            type Value = ($($member::Value,)+);

            #[expect(non_snake_case, reason = "each member goes by the name of its type")]
            fn chosen(self, asked: &mut Criteria) -> ReadAs<Self::Value> {
                let ($($member,)+) = self;
                let read = ($($member.chosen(asked),)+);
                ReadAs::built(move |row: &mut RowReader<'_>| {
                    let ($($member,)+) = &read;
                    Ok(($($member.read(row)?,)+))
                })
            }
        }

        impl<Of, $($member: Groupable<Of>),+> Groupable<Of> for ($($member,)+) {}
    )+};
}

selected_together!(
    (A B), (A B C), (A B C D), (A B C D E), (A B C D E F), (A B C D E F G), (A B C D E F G H)
);
