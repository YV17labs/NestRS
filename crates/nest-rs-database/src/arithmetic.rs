//! `+`, `-` and `*` on a column, which the database computes.

use std::ops::{Add, Mul, Sub};

use crate::column::Column;
use crate::comparison::Compared;
use crate::decimal::Decimal;
use crate::expression::{Expr, Expression};
use crate::order::Nulls;
use crate::value::{ColumnType, Numeric, Scalar};

macro_rules! arithmetic {
    ($($of:ident: $($op:ident $method:ident $sign:literal),+;)+) => {$($(
        /// Null where either side is.
        impl<E, T, V> $op<V> for $of<E, T>
        where
            T: ColumnType<Scalar: Numeric>,
            V: Compared<E, T::Scalar>,
        {
            type Output = Expression<E, <V::Nulls as Nulls>::Of<T>>;

            fn $method(self, other: V) -> Self::Output {
                let sides = vec![self.into(), other.compared()];
                Expression::new(Expr::Written(&["", $sign, ""], sides))
            }
        }
    )+)+};
}

arithmetic! {
    Column: Add add " + ", Sub sub " - ", Mul mul " * ";
    Expression: Add add " + ", Sub sub " - ", Mul mul " * ";
}

/// `10 - Post::used`, as `Post::used - 10`.
macro_rules! starting_from_a_number {
    ($($rust:ident)+) => {$(starting_from_a_number!(
        $rust: Column Add add, Column Sub sub, Column Mul mul,
        Expression Add add, Expression Sub sub, Expression Mul mul
    );)+};
    ($rust:ident: $($of:ident $op:ident $method:ident),+) => {$(
        impl<E, T: ColumnType<Scalar = $rust>> $op<$of<E, T>> for $rust {
            type Output = Expression<E, T>;

            fn $method(self, other: $of<E, T>) -> Self::Output {
                let number = Expression::<E, T>::new(Expr::Value(Scalar::into_value(self)));
                Expression::new($op::$method(number, other).into())
            }
        }
    )+};
}

starting_from_a_number!(i8 i16 i32 i64 f32 f64 Decimal);
