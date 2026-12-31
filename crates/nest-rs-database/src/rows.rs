//! [`Rows`] — what the rows of an entity add up to: how many, their sum, their average, the least and
//! the greatest.

use std::marker::PhantomData;
use std::net::IpAddr;

use crate::column::Column;
use crate::date::Date;
use crate::decimal::Decimal;
use crate::expression::{Expr, Expression};
use crate::local_date_time::LocalDateTime;
use crate::order::Nulls;
use crate::settable::OfRows;
use crate::stored_as::StoredAs;
use crate::time::Time;
use crate::timestamp::Timestamp;
use crate::value::{ColumnType, Equal, Numeric, Ranked, Scalar};

/// The rows of `E` that an aggregate is computed of: `Order::total.sum()` is an
/// `Expression<Rows<Order>, _>`, a value of them all and of none of them.
///
/// Of one group, a sum, an average, a least and a greatest are what the column may hold, an `Option`
/// where it may be null: a group holds a row at least, and may hold nothing but nulls. Of a whole
/// select each is an `Option`, since there may be no row. A count is never one.
pub struct Rows<E>(PhantomData<fn() -> E>);

/// What is written around integers for their sum: the server adds them up past an `i64`, and fails as it
/// casts the sum to one.
pub(crate) const SUM_OF_INTEGERS: &[&str] = &["pg_catalog.sum(", ")::pg_catalog.int8"];

/// A number the database adds up.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is not added up",
    note = "a sum and an average take a number"
)]
pub trait Summed: Numeric {
    /// What a sum of it is.
    type Sum: Scalar;
    /// What an average of it is.
    type Average: Scalar;
    /// What is written around it for its sum.
    const SUM: &'static [&'static str];
    /// Whether adding it to another may pass what it holds, which fences it from the rows left out: a
    /// server may add up below a join, before a condition on what it joins.
    const PASSES: bool;
}

macro_rules! summed {
    ($($($rust:ty),+ => $sum:ty, $average:ty, $written:expr, $passes:literal;)+) => {$($(
        impl Summed for $rust {
            type Sum = $sum;
            type Average = $average;
            const SUM: &'static [&'static str] = $written;
            const PASSES: bool = $passes;
        }
    )+)+};
}

const SUM: &[&str] = &["pg_catalog.sum(", ")"];

summed! {
    i8, i16, i32, i64 => i64, Decimal, SUM_OF_INTEGERS, false;
    Decimal => Decimal, Decimal, SUM, false;
    f32 => f32, f64, SUM, true;
    f64 => f64, f64, SUM, true;
}

#[diagnostic::do_not_recommend]
impl<S: StoredAs<As: Summed>> Summed for S {
    type Sum = <S::As as Summed>::Sum;
    type Average = <S::As as Summed>::Average;
    const SUM: &'static [&'static str] = <S::As as Summed>::SUM;
    const PASSES: bool = <S::As as Summed>::PASSES;
}

/// A value the database tells the least and the greatest of.
#[diagnostic::on_unimplemented(
    message = "no `{Self}` is the least or the greatest",
    note = "take the first row of an order: `.order_by(Task::state.in_order_of([…])).select(Task::state).one()`"
)]
pub trait Extreme: Ranked {}

macro_rules! extreme {
    ($($rust:ty),+) => {$(impl Extreme for $rust {})+};
}

extreme!(
    String,
    i8,
    i16,
    i32,
    i64,
    f32,
    f64,
    Decimal,
    Timestamp,
    Date,
    Time,
    LocalDateTime,
    IpAddr,
    Vec<u8>
);

/// What a column of type `T` adds up to, a `S`, or tells the least of.
type OfThem<T, S> = OfRows<<<T as ColumnType>::Nulls as Nulls>::Of<S>>;

macro_rules! aggregates {
    ($($of:ident),+) => {$(
        impl<E, T: ColumnType> $of<E, T> {
            /// How many rows hold one that is not null.
            pub fn count(self) -> Expression<Rows<E>, i64> {
                Expression::new(Expr::Sure(&["pg_catalog.count(", ")"], vec![self.into()]))
            }

            /// How many it holds that are not null, each counted once.
            pub fn count_distinct(self) -> Expression<Rows<E>, i64>
            where
                T::Scalar: Equal,
            {
                let texts = &["pg_catalog.count(DISTINCT ", ")"];
                Expression::new(Expr::Sure(texts, vec![self.into()]))
            }

            /// What it adds up to, as [`Rows`] says where there is nothing to add: an `i64` for an
            /// integer, past which the server refuses it, and its own type for any other number.
            pub fn sum<S: Scalar>(self) -> Expression<Rows<E>, OfThem<T, S>>
            where
                T::Scalar: Summed<Sum = S>,
            {
                Expression::new(added::<T::Scalar>(T::Scalar::SUM, self.into()))
            }

            /// Its average, as [`Rows`] says where there is none: a `Decimal`, or an `f64` for a
            /// float.
            pub fn avg<S: Scalar>(self) -> Expression<Rows<E>, OfThem<T, S>>
            where
                T::Scalar: Summed<Average = S>,
            {
                Expression::new(added::<T::Scalar>(&["pg_catalog.avg(", ")"], self.into()))
            }

            /// The least it holds, as [`Rows`] says where there is none.
            pub fn min(self) -> Expression<Rows<E>, OfThem<T, T::Scalar>>
            where
                T::Scalar: Extreme,
            {
                Expression::new(Expr::Sure(&["pg_catalog.min(", ")"], vec![self.into()]))
            }

            /// The greatest it holds, as [`Rows`] says where there is none.
            pub fn max(self) -> Expression<Rows<E>, OfThem<T, T::Scalar>>
            where
                T::Scalar: Extreme,
            {
                Expression::new(Expr::Sure(&["pg_catalog.max(", ")"], vec![self.into()]))
            }
        }
    )+};
}

aggregates!(Column, Expression);

/// `texts` around a number that is added up.
fn added<T: Summed>(texts: &'static [&'static str], held: Expr) -> Expr {
    match T::PASSES {
        true => Expr::Written(texts, vec![held]),
        false => Expr::Sure(texts, vec![held]),
    }
}
