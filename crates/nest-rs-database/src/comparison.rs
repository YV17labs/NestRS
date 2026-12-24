//! The comparisons a column and an expression share, and what each takes.

use std::ops::{Bound, Range, RangeBounds, RangeFrom, RangeInclusive, RangeTo, RangeToInclusive};

use crate::column::Column;
use crate::condition::{Condition, Node, Op};
use crate::date::Date;
use crate::expression::{Expr, Expression};
use crate::order::Nulls;
use crate::timestamp::Timestamp;
use crate::value::{ColumnType, Ordered, Scalar, Value};

/// A value of the type `T` a column holds, owned or borrowed, or what reads as one. A
/// comparison takes each of them too, whatever its entity: the bound holds it.
#[diagnostic::on_unimplemented(message = "the column holds a `{T}`, and this is a `{Self}`")]
pub trait Given<T>: Compared<(), T> {
    /// The value.
    fn given(self) -> T;
}

#[diagnostic::do_not_recommend]
impl<T: Scalar> Given<T> for T {
    fn given(self) -> T {
        self
    }
}

#[diagnostic::do_not_recommend]
impl<T: Scalar> Given<T> for &T {
    fn given(self) -> T {
        self.clone()
    }
}

impl Given<String> for &str {
    fn given(self) -> String {
        self.to_owned()
    }
}

/// An item of a borrowed list of texts.
impl Given<String> for &&str {
    fn given(self) -> String {
        (*self).to_owned()
    }
}

/// What a comparison on `E` takes beside a `T`: a value, owned or borrowed, or another
/// column or expression of `E`. An `Option` is one in a slot alone, since no comparison
/// asks for it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not compare with a `{T}`",
    label = "the column holds a `{T}`",
    note = "a secret is compared with a `Secret::from(...)`",
    note = "a null is asked with `.is_null()` or `.is_not_null()`, never compared"
)]
pub trait Compared<E, T> {
    /// The other side of the comparison.
    fn compared(self) -> Expr;
}

#[diagnostic::do_not_recommend]
impl<E, T: ColumnType> Compared<E, T> for T {
    fn compared(self) -> Expr {
        Expr::Value(ColumnType::into_value(self))
    }
}

#[diagnostic::do_not_recommend]
impl<E, T: ColumnType> Compared<E, T> for &T {
    fn compared(self) -> Expr {
        Expr::Value(ColumnType::into_value(self.clone()))
    }
}

impl<E> Compared<E, String> for &str {
    fn compared(self) -> Expr {
        Expr::Value(Value::Text(self.to_owned()))
    }
}

/// An item of a borrowed list of texts.
#[diagnostic::do_not_recommend]
impl<E> Compared<E, String> for &&str {
    fn compared(self) -> Expr {
        Expr::Value(Value::Text((*self).to_owned()))
    }
}

impl<E, C: ColumnType> Compared<E, C::Scalar> for Column<E, C> {
    fn compared(self) -> Expr {
        self.into()
    }
}

impl<E, C: ColumnType> Compared<E, C::Scalar> for Expression<E, C> {
    fn compared(self) -> Expr {
        self.into()
    }
}

/// A range of what `within` takes for a `T`. It says the one type its ends have, which a
/// range of borrows leaves open to `RangeBounds`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no range of `{T}`",
    note = "write `1..10`, `1..=10`, `1..`, `..10` or `..=10`"
)]
pub trait Bounds<T>: RangeBounds<Self::End> {
    /// What its ends hold.
    type End: Given<T> + Clone;
}

macro_rules! ranges {
    ($($range:ident),+) => {$(
        impl<T, V: Given<T> + Clone> Bounds<T> for $range<V> {
            type End = V;
        }
    )+};
}

ranges!(Range, RangeInclusive, RangeFrom, RangeTo, RangeToInclusive);

fn compare<E>(left: impl Into<Expr>, op: Op, right: Expr) -> Condition<E> {
    Condition::new(Node::compare(left.into(), op, right))
}

fn value<T: Scalar>(given: impl Given<T>) -> Expr {
    Expr::Value(Scalar::into_value(given.given()))
}

/// Several values, bound as one.
pub(crate) fn list<T: Scalar>(given: impl IntoIterator<Item: Given<T>>) -> Expr {
    let values = given.into_iter().map(|one| Scalar::into_value(one.given()));
    Expr::Value(Value::List(T::SQL, values.collect()))
}

/// `text` with every character a pattern reads as another escaped.
fn escaped(text: impl Given<String>) -> String {
    let mut escaped = String::new();
    for letter in text.given().chars() {
        if matches!(letter, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(letter);
    }
    escaped
}

macro_rules! comparisons {
    ($($of:ident),+) => {$(
        impl<E, T: ColumnType> $of<E, T> {
            /// It is `value`.
            pub fn eq(self, value: impl Compared<E, T::Scalar>) -> Condition<E> {
                compare(self, Op::Eq, value.compared())
            }

            /// It is another than `value`, and not null.
            pub fn ne(self, value: impl Compared<E, T::Scalar>) -> Condition<E> {
                compare(self, Op::Ne, value.compared())
            }

            /// It is past `value`.
            pub fn gt(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ordered,
            {
                compare(self, Op::Gt, value.compared())
            }

            /// It is `value` or past it.
            pub fn gte(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ordered,
            {
                compare(self, Op::Gte, value.compared())
            }

            /// It is before `value`.
            pub fn lt(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ordered,
            {
                compare(self, Op::Lt, value.compared())
            }

            /// It is `value` or before it.
            pub fn lte(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ordered,
            {
                compare(self, Op::Lte, value.compared())
            }

            /// It is another than `value`, a null being one too.
            pub fn is_distinct_from(self, value: impl Compared<E, T::Scalar>) -> Condition<E> {
                compare(self, Op::DistinctFrom, value.compared())
            }

            /// It is one of `values`; an empty list matches nothing.
            pub fn is_in(
                self,
                values: impl IntoIterator<Item: Given<T::Scalar>>,
            ) -> Condition<E> {
                compare(self, Op::In, list(values))
            }

            /// It is none of `values`; an empty list matches everything.
            pub fn not_in(
                self,
                values: impl IntoIterator<Item: Given<T::Scalar>>,
            ) -> Condition<E> {
                compare(self, Op::NotIn, list(values))
            }

            /// It is inside `range`, whose end is out (`1..10`) or in (`1..=10`).
            pub fn within(self, range: impl Bounds<T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ordered,
            {
                let held: Expr = self.into();
                let bounds = [
                    (range.start_bound(), Op::Gte, Op::Gt),
                    (range.end_bound(), Op::Lte, Op::Lt),
                ];
                let bounds = bounds.into_iter().filter_map(|(bound, included, excluded)| {
                    let (op, bound) = match bound {
                        Bound::Included(bound) => (included, bound),
                        Bound::Excluded(bound) => (excluded, bound),
                        Bound::Unbounded => return None,
                    };
                    Some(Node::compare(held.clone(), op, value(bound.clone())))
                });
                Condition::new(Node::All(bounds.collect()))
            }
        }

        impl<E, T: Scalar> $of<E, Option<T>> {
            /// It is null.
            pub fn is_null(self) -> Condition<E> {
                Condition::new(Node::Null(self.into(), true))
            }

            /// It is not null.
            pub fn is_not_null(self) -> Condition<E> {
                Condition::new(Node::Null(self.into(), false))
            }
        }

        impl<E, T: ColumnType<Scalar = Timestamp>> $of<E, T> {
            /// The day it falls on in `zone`, one the database's own list of zones holds; null
            /// where it is null.
            pub fn date_in(
                self,
                zone: impl Given<String>,
            ) -> Expression<E, <T::Nulls as Nulls>::Of<Date>> {
                Expression::new(Expr::Written(
                    &["(", " AT TIME ZONE ", ")::date"],
                    vec![self.into(), value(zone)],
                ))
            }
        }

        impl<E, T: ColumnType<Scalar = String>> $of<E, T> {
            /// `text` stands in it, `%` and `_` being letters like any other.
            pub fn contains(self, text: impl Given<String>) -> Condition<E> {
                self.like(format!("%{}%", escaped(text)))
            }

            /// It starts with `text`, `%` and `_` being letters like any other.
            pub fn starts_with(self, text: impl Given<String>) -> Condition<E> {
                self.like(format!("{}%", escaped(text)))
            }

            /// It ends with `text`, `%` and `_` being letters like any other.
            pub fn ends_with(self, text: impl Given<String>) -> Condition<E> {
                self.like(format!("%{}", escaped(text)))
            }

            /// It follows `pattern`, taken as written.
            pub fn like(self, pattern: impl Given<String>) -> Condition<E> {
                compare(self, Op::Like, value(pattern))
            }

            /// It follows `pattern`, taken as written, whatever the case.
            pub fn ilike(self, pattern: impl Given<String>) -> Condition<E> {
                compare(self, Op::ILike, value(pattern))
            }

            /// It in lower case, as is whatever it is compared with.
            pub fn ignore_case(self) -> Expression<E, T> {
                let held: Expr = self.into();
                Expression::new(held.caseless())
            }
        }
    )+};
}

comparisons!(Column, Expression);
