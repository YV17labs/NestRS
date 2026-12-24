//! `+`, `-` and `*` on a column, which the database computes.

use std::ops::{Add, Mul, Sub};

use crate::column::Column;
use crate::comparison::Compared;
use crate::expression::{Expr, Expression};
use crate::order::Nulls;
use crate::value::{ColumnType, Numeric};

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
