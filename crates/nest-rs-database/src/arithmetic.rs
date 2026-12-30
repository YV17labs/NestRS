//! `+`, `-` and `*` on a column, which the database computes.

use std::ops::{Add, Mul, Sub};

use crate::column::Column;
use crate::comparison::Compared;
use crate::decimal::Decimal;
use crate::expression::{Expr, Expression};
use crate::order::Computed;
use crate::sql::operator;
use crate::value::{ColumnType, Numeric};

/// `10 - Post::used`, as `Post::used - 10`.
macro_rules! from_a_number {
    ($of:ident $op:ident $method:ident $sign:literal: $($rust:ident)+) => {$(
        impl<E, T: ColumnType<Scalar = $rust>> $op<$of<E, T>> for $rust {
            type Output = Expression<E, T>;

            fn $method(self, other: $of<E, T>) -> Self::Output {
                let sides = vec![Compared::<E, $rust>::compared(self), other.into()];
                Expression::new(Expr::Written(&["", operator!($sign), ""], sides))
            }
        }
    )+};
}

macro_rules! arithmetic {
    ($($of:ident: $($op:ident $method:ident $sign:literal),+;)+) => {$($(
        /// Null where either side is, and of no row where either is.
        impl<E, T, V> $op<V> for $of<E, T>
        where
            T: ColumnType<Scalar: Numeric>,
            V: Compared<E, T::Scalar>,
        {
            type Output = Expression<E, Computed<T, V::Held>>;

            fn $method(self, other: V) -> Self::Output {
                let sides = vec![self.into(), other.compared()];
                Expression::new(Expr::Written(&["", operator!($sign), ""], sides))
            }
        }

        from_a_number!($of $op $method $sign: i8 i16 i32 i64 f32 f64 Decimal);
    )+)+};
}

arithmetic! {
    Column: Add add "+", Sub sub "-", Mul mul "*";
    Expression: Add add "+", Sub sub "-", Mul mul "*";
}
