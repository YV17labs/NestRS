//! [`Selectable`] — the values a select answers in the place of its rows.

use crate::column::Column;
use crate::criteria::Criteria;
use crate::expression::Expression;
use crate::order::Nulls;
use crate::read_as::ReadAs;
use crate::row_reader::RowReader;
use crate::value::ColumnType;

/// What a column of type `T`, or a value computed as one, answers: an `Option` where it may hold a
/// null, or where what is computed of the rows is of none.
pub type Answered<T> = <<T as ColumnType>::OfNoRow as Nulls>::Of<<T as ColumnType>::Scalar>;

/// What `select` takes of the rows of `E`, and `aggregate` of them all, which are [`Rows`] of `E`.
///
/// [`Rows`]: crate::aggregate::Rows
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
        asked.answer::<T>(self.into())
    }
}

impl<E, T: ColumnType> Selectable<E> for Expression<E, T> {
    type Value = Answered<T>;

    fn chosen(self, asked: &mut Criteria) -> ReadAs<Self::Value> {
        asked.answer::<T>(self.into())
    }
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
    )+};
}

selected_together!(
    (A B), (A B C), (A B C D), (A B C D E), (A B C D E F), (A B C D E F G), (A B C D E F G H)
);
