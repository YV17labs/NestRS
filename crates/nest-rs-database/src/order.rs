//! [`OrderBy`] — which rows a select answers first.

use std::marker::PhantomData;

use crate::column::Column;
use crate::comparison::{Given, list};
use crate::condition::Condition;
use crate::expression::{Expr, Expression};
use crate::settable::{InGroup, OfRows};
use crate::value::{ColumnType, Ordered, Ranked};

/// The rows of `E` in the order of a column or of an expression. `N` is [`Said`] once it
/// says where its nulls go, which an order of a column that is never null need not.
pub struct OrderBy<E, N> {
    order: Order,
    of: PhantomData<fn() -> (E, N)>,
}

/// The nulls have their place, or the column holds none.
pub struct Said;

/// The nulls have no place yet: Postgres puts them last when ascending and first when
/// descending, which no one asked for.
pub struct Unsaid;

/// Whether a column's nulls have their place, and so what an expression made of it answers.
pub trait Nulls {
    /// A `T`, or an `Option` of what it holds where the column may be null.
    type Of<T: ColumnType>: ColumnType<Scalar = T::Scalar>;
    /// The same where there may be no row to compute it of.
    type OfRows<T: ColumnType>: ColumnType<Scalar = T::Scalar>;
    /// The same for a member of a group, which a write sets to what a `T` holds alone.
    type Member<T: ColumnType>: ColumnType<Scalar = T::Scalar>;
}

/// A `T` computed of an `O`, missing wherever it may be.
pub(crate) type Computed<T, O> =
    <<O as ColumnType>::Nulls as Nulls>::Of<<<O as ColumnType>::OfNoRow as Nulls>::OfRows<T>>;

impl Nulls for Said {
    type Of<T: ColumnType> = T;
    type OfRows<T: ColumnType> = T;
    type Member<T: ColumnType> = T;
}

impl Nulls for Unsaid {
    type Of<T: ColumnType> = Option<T::Scalar>;
    type OfRows<T: ColumnType> = OfRows<T>;
    type Member<T: ColumnType> = InGroup<T>;
}

/// What an order says before a select takes it.
#[diagnostic::on_unimplemented(
    message = "the column may be null — say `.nulls_first()` or `.nulls_last()`",
    label = "nothing says where its nulls go"
)]
pub trait NullsSaid {}

impl NullsSaid for Said {}

/// What a condition asks for a null.
#[diagnostic::on_unimplemented(message = "this is never null", label = "nothing to ask")]
pub trait Nullable {}

impl Nullable for Unsaid {}

/// One order of a statement's rows, whatever their entity.
#[derive(Clone, PartialEq)]
pub struct Order {
    pub(crate) by: Expr,
    pub(crate) descending: bool,
    pub(crate) nulls: &'static str,
}

impl<E, N> OrderBy<E, N> {
    fn new(by: Expr, descending: bool, nulls: &'static str) -> Self {
        Self {
            order: Order {
                by,
                descending,
                nulls,
            },
            of: PhantomData,
        }
    }
}

impl<E> OrderBy<E, Unsaid> {
    /// The rows holding a null before every other.
    pub fn nulls_first(self) -> OrderBy<E, Said> {
        OrderBy::new(self.order.by, self.order.descending, " NULLS FIRST")
    }

    /// The rows holding a null after every other.
    pub fn nulls_last(self) -> OrderBy<E, Said> {
        OrderBy::new(self.order.by, self.order.descending, " NULLS LAST")
    }
}

impl<E, N> From<OrderBy<E, N>> for Order {
    fn from(order: OrderBy<E, N>) -> Self {
        order.order
    }
}

macro_rules! orders {
    ($($of:ident),+) => {$(
        impl<E, T: ColumnType> $of<E, T> {
            /// The least first.
            pub fn asc(self) -> OrderBy<E, T::Nulls>
            where
                T::Scalar: Ranked,
            {
                OrderBy::new(self.into(), false, "")
            }

            /// The greatest first.
            pub fn desc(self) -> OrderBy<E, T::Nulls>
            where
                T::Scalar: Ranked,
            {
                OrderBy::new(self.into(), true, "")
            }

            /// The rows holding the first of `values`, then the second and on, and every
            /// other row last.
            pub fn in_order_of(
                self,
                values: impl IntoIterator<Item: Given<T::Scalar>>,
            ) -> OrderBy<E, Said>
            where
                T::Scalar: Ordered,
            {
                let held: Expr = self.into();
                let values = match held.is_caseless() {
                    true => list(values).caseless(),
                    false => list(values),
                };
                let place = Expr::Position(Box::new(values), Box::new(held));
                OrderBy::new(place, false, " NULLS LAST")
            }
        }
    )+};
}

orders!(Column, Expression);

impl<E> Condition<E> {
    /// The rows that do not meet it first, one of which it is unknown being none that does:
    /// `Author::posts.exists().asc()` puts first those of no post.
    pub fn asc(self) -> OrderBy<E, Said> {
        OrderBy::new(self.met(), false, "")
    }

    /// The rows meeting it first.
    pub fn desc(self) -> OrderBy<E, Said> {
        OrderBy::new(self.met(), true, "")
    }
}
