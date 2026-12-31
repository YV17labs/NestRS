//! The comparisons a column and an expression share, and what each takes.

use std::ops::{Bound, Range, RangeBounds, RangeFrom, RangeInclusive, RangeTo, RangeToInclusive};

use crate::column::Column;
use crate::condition::{Condition, Node, Op};
use crate::date::Date;
use crate::day;
use crate::expression::{Expr, Expression};
use crate::order::{Computed, Nullable};
use crate::rows::Rows;
use crate::sql::operator;
use crate::text::TextError;
use crate::timestamp::Timestamp;
use crate::value::{
    Array, ColumnType, Equal, Listed, Ranked, Scalar, SqlType, Textual, Value, Whole,
};

/// A value of the type `T` a column holds, owned or borrowed, or what reads as one. A
/// comparison takes each of them too, whatever its entity: the bound holds it.
#[diagnostic::on_unimplemented(message = "the column holds a `{T}`, and this is a `{Self}`")]
pub trait Given<T>: Compared<(), T> {
    /// The value.
    fn given(self) -> T;
}

#[diagnostic::do_not_recommend]
impl<T: Scalar + Whole> Given<T> for T {
    fn given(self) -> T {
        self
    }
}

#[diagnostic::do_not_recommend]
impl<T: Scalar + Whole> Given<T> for &T {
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
    note = "a null is asked with `.is_null()`; a text is parsed into a date, a decimal or an id first, `\"2026-12-24\".parse::<Date>()?`; a secret is a `Secret::from(...)`",
    note = "a select answers several values: look in it, `.is_in(...)`, or compare with the one its rows add up to, `.aggregate(Order::total.max())`"
)]
pub trait Compared<E, T> {
    /// What it holds, and whether it may be null.
    type Held: ColumnType;

    /// The other side of the comparison.
    fn compared(self) -> Expr;
}

#[diagnostic::do_not_recommend]
impl<E, T: Whole> Compared<E, T> for T {
    type Held = T;

    fn compared(self) -> Expr {
        Expr::Value(ColumnType::into_value(self))
    }
}

#[diagnostic::do_not_recommend]
impl<E, T: Whole> Compared<E, T> for &T {
    type Held = T;

    fn compared(self) -> Expr {
        Expr::Value(ColumnType::into_value(self.clone()))
    }
}

impl<E> Compared<E, String> for &str {
    type Held = String;

    fn compared(self) -> Expr {
        Expr::Value(Value::Text(self.to_owned()))
    }
}

/// An item of a borrowed list of texts.
#[diagnostic::do_not_recommend]
impl<E> Compared<E, String> for &&str {
    type Held = String;

    fn compared(self) -> Expr {
        Expr::Value(Value::Text((*self).to_owned()))
    }
}

/// Whether a row meets it, no where it is unknown.
impl<E> Compared<E, bool> for Condition<E> {
    type Held = bool;

    fn compared(self) -> Expr {
        self.met()
    }
}

/// So that a list of arrays is refused once, for what it lists.
#[diagnostic::do_not_recommend]
impl<T: Listed + Whole> Given<Vec<T>> for Vec<T> {
    fn given(self) -> Vec<T> {
        self
    }
}

impl Given<Vec<u8>> for &[u8] {
    fn given(self) -> Vec<u8> {
        self.to_vec()
    }
}

impl<E> Compared<E, Vec<u8>> for &[u8] {
    type Held = Vec<u8>;

    fn compared(self) -> Expr {
        Expr::Value(Value::Bytes(self.to_vec()))
    }
}

/// One array, whatever its length: `{Post::id} = ANY({ids})`.
impl<E, T: Listed, I: Given<T>> Compared<E, Vec<T>> for Vec<I> {
    type Held = Vec<T>;

    fn compared(self) -> Expr {
        list::<T>(self)
    }
}

impl<'l, E, T: Listed, I> Compared<E, Vec<T>> for &'l Vec<I>
where
    &'l I: Given<T>,
{
    type Held = Vec<T>;

    fn compared(self) -> Expr {
        list::<T>(self)
    }
}

impl<'l, E, T: Listed, I> Compared<E, Vec<T>> for &'l [I]
where
    &'l I: Given<T>,
{
    type Held = Vec<T>;

    fn compared(self) -> Expr {
        list::<T>(self)
    }
}

macro_rules! of_a_row {
    ($($of:ident: $asked:ty),+) => {$(
        impl<E, C: ColumnType> Compared<$asked, C::Scalar> for $of<E, C> {
            type Held = C;

            fn compared(self) -> Expr {
                self.into()
            }
        }
    )+};
}

// What is asked of rows takes a column of theirs, which the text of a filtered sum names.
of_a_row!(Column: E, Expression: E, Column: Rows<E>, Expression: Rows<E>);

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

/// What `is_in` looks in for a `T`: a list, or a select of one value, whose nulls are none.
#[diagnostic::on_unimplemented(
    message = "`{Self}` lists no `{T}`",
    label = "neither a list of `{T}` nor a select of one",
    note = "`is_in` takes a list, `[1, 2]`, or a select of one value, `Repo::<User>::scoped(Read).select(User::id)`; one value of all the rows is compared, `.eq(orders.aggregate(Order::total.max()))`"
)]
pub trait Values<T> {
    /// That `held`, which may be null where `nullable`, is one of them.
    fn hold<E>(self, held: Expr, nullable: bool) -> Condition<E>;
}

impl<T: Listed, L: IntoIterator<Item: Given<T>>> Values<T> for L {
    fn hold<E>(self, held: Expr, _: bool) -> Condition<E> {
        compare(held, Op::In, list(self))
    }
}

/// What a select of one `T` answers: it, or an `Option` where it may be null.
#[diagnostic::on_unimplemented(
    message = "the column holds a `{T}`, and this select answers a `{Self}`",
    label = "answers a `{Self}`",
    note = "one value of all the rows is `.aggregate(Order::total.max())`, and how many they are `.count()`, an `i64`"
)]
pub trait OneValue<T> {
    /// What it holds, and whether it may be null.
    type Held: ColumnType;
}

#[diagnostic::do_not_recommend]
impl<T: Scalar + Whole> OneValue<T> for T {
    type Held = T;
}

#[diagnostic::do_not_recommend]
impl<T: Scalar + Whole> OneValue<T> for Option<T> {
    type Held = Self;
}

/// How many rows there are.
impl OneValue<i64> for u64 {
    type Held = i64;
}

fn compare<E>(left: impl Into<Expr>, op: Op, right: Expr) -> Condition<E> {
    Condition::new(Node::compare(left.into(), op, right))
}

fn value<T: Scalar>(given: impl Given<T>) -> Expr {
    Expr::Value(Scalar::into_value(given.given()))
}

/// Several values, bound as one.
pub(crate) fn list<T: Listed>(given: impl IntoIterator<Item: Given<T>>) -> Expr {
    let values = given.into_iter().map(|one| Scalar::into_value(one.given()));
    Expr::Value(Value::List(&T::SQL, values.collect()))
}

/// `text` with every character a pattern reads as another escaped.
fn escaped(text: String) -> String {
    let mut escaped = String::new();
    for letter in text.chars() {
        if matches!(letter, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(letter);
    }
    escaped
}

const NOTHING_ESCAPED: &str = "a pattern ends with a `\\`, which escapes the letter after it";

/// `pattern`, refused where the server would fail on the rows it follows up to its end.
fn as_written(pattern: String) -> Expr {
    let escapes = pattern.len() - pattern.trim_end_matches('\\').len();
    Expr::Value(if escapes.is_multiple_of(2) {
        Value::Text(pattern)
    } else {
        Value::Refused(SqlType::Text, NOTHING_ESCAPED)
    })
}

/// A value a `P` may stand in: a part in a text, an item in an array.
#[diagnostic::on_unimplemented(
    message = "a `{Self}` is neither a text nor an array, which `contains` looks in",
    note = "a secret is compared for equality alone: a search in it would tell it letter by letter"
)]
pub trait Containing<P>: Scalar {
    /// That `part` stands in `held`.
    fn contains<E>(held: Expr, part: P) -> Condition<E>;
}

impl<P: Given<Self>> Containing<P> for String {
    fn contains<E>(held: Expr, part: P) -> Condition<E> {
        let pattern = Value::Text(format!("%{}%", escaped(part.given())));
        compare(held, Op::Like, Expr::Value(pattern))
    }
}

impl<T: Listed, P: Given<T>> Containing<P> for Vec<T> {
    fn contains<E>(held: Expr, part: P) -> Condition<E> {
        holds_all(held, Expr::Value(Scalar::into_value(vec![part.given()])))
    }
}

/// That the array `held` holds every item of `items`.
fn holds_all<E>(held: Expr, items: Expr) -> Condition<E> {
    Condition::new(Node::Sure(&["", operator!("@>"), ""], vec![held, items]))
}

macro_rules! comparisons {
    ($($of:ident),+) => {$(
        impl<E, T: ColumnType> $of<E, T> {
            /// It is `value`.
            pub fn eq(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Equal,
            {
                compare(self, Op::Eq, value.compared())
            }

            /// It is another than `value`, and not null.
            pub fn ne(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Equal,
            {
                compare(self, Op::Ne, value.compared())
            }

            /// It is past `value`.
            pub fn gt(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ranked,
            {
                compare(self, Op::Gt, value.compared())
            }

            /// It is `value` or past it.
            pub fn gte(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ranked,
            {
                compare(self, Op::Gte, value.compared())
            }

            /// It is before `value`.
            pub fn lt(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ranked,
            {
                compare(self, Op::Lt, value.compared())
            }

            /// It is `value` or before it.
            pub fn lte(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ranked,
            {
                compare(self, Op::Lte, value.compared())
            }

            /// It is another than `value`, a null being one too.
            pub fn is_distinct_from(self, value: impl Compared<E, T::Scalar>) -> Condition<E>
            where
                T::Scalar: Equal,
            {
                Condition::new(Node::Distinct(self.into(), value.compared()))
            }

            /// It is one of `values`: a list, or what a select of one value answers, whose nulls are
            /// none of them, `Comment::post_id.is_in(drafts.select(Post::id))`. An empty one matches
            /// nothing.
            pub fn is_in(self, values: impl Values<T::Scalar>) -> Condition<E> {
                values.hold(self.into(), T::NULLABLE)
            }

            /// It is none of `values`, as [`is_in`](Self::is_in) reads them; an empty list matches
            /// everything.
            pub fn not_in(self, values: impl Values<T::Scalar>) -> Condition<E> {
                !self.is_in(values)
            }

            /// It is inside `range`, whose end is out (`1..10`) or in (`1..=10`).
            pub fn within(self, range: impl Bounds<T::Scalar>) -> Condition<E>
            where
                T::Scalar: Ranked,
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

            /// `part` stands in it: a text in a text, `%` and `_` being letters like any
            /// other, or an item in an array.
            pub fn contains<P>(self, part: P) -> Condition<E>
            where
                T::Scalar: Containing<P>,
            {
                <T::Scalar as Containing<P>>::contains(self.into(), part)
            }
        }

        impl<E, T: ColumnType<Scalar: Array>> $of<E, T> {
            /// Every one of `values` stands in it, whatever their order.
            pub fn contains_all(
                self,
                values: impl IntoIterator<Item: Given<<T::Scalar as Array>::Item>>,
            ) -> Condition<E> {
                holds_all(self.into(), list(values))
            }

            /// One of `values` at least stands in it.
            pub fn overlaps(
                self,
                values: impl IntoIterator<Item: Given<<T::Scalar as Array>::Item>>,
            ) -> Condition<E> {
                let slots = vec![self.into(), list(values)];
                Condition::new(Node::Sure(&["", operator!("&&"), ""], slots))
            }

            /// How many items it holds; null where it is null.
            pub fn len(self) -> Expression<E, Computed<i32, T>> {
                Expression::new(Expr::Written(&["pg_catalog.cardinality(", ")"], vec![self.into()]))
            }

            /// It with `item` past its last one, a null array being an empty one.
            pub fn append(
                self,
                item: impl Given<<T::Scalar as Array>::Item>,
            ) -> Expression<E, T> {
                let slots = vec![self.into(), value(item)];
                Expression::new(Expr::Written(&["pg_catalog.array_append(", ", ", ")"], slots))
            }
        }

        impl<E, T: ColumnType> $of<E, T> {
            /// It is null.
            pub fn is_null(self) -> Condition<E>
            where
                T::Nulls: Nullable,
            {
                Condition::new(Node::Null(self.into(), true))
            }

            /// It is not null.
            pub fn is_not_null(self) -> Condition<E>
            where
                T::Nulls: Nullable,
            {
                Condition::new(Node::Null(self.into(), false))
            }
        }

        impl<E, T: ColumnType<Scalar = Timestamp>> $of<E, T> {
            /// The day it falls on in `zone`, named as [`Date::in_zone`] takes one; null where
            /// it is null. The server counts it, by its own copy of the IANA database.
            pub fn date_in(
                self,
                zone: impl Given<String>,
            ) -> Expression<E, Computed<Date, T>> {
                let zone = zone.given();
                // Postgres reads one it does not know as an offset, its sign inverted.
                let zone = match day::zone(&zone) {
                    Ok(_) => Value::Text(zone),
                    Err(TextError(why)) => Value::Refused(SqlType::Text, why),
                };
                // The last instant a server holds is out of its range in a zone ahead of UTC.
                Expression::new(Expr::Written(
                    &["(", " AT TIME ZONE ", ")::pg_catalog.date"],
                    vec![self.into(), Expr::Value(zone)],
                ))
            }
        }

        impl<E, T: ColumnType<Scalar: Textual>> $of<E, T> {
            /// It starts with `text`, `%` and `_` being letters like any other.
            pub fn starts_with(self, text: impl Given<String>) -> Condition<E> {
                self.like(format!("{}%", escaped(text.given())))
            }

            /// It ends with `text`, `%` and `_` being letters like any other.
            pub fn ends_with(self, text: impl Given<String>) -> Condition<E> {
                self.like(format!("%{}", escaped(text.given())))
            }

            /// It follows `pattern`, taken as written.
            pub fn like(self, pattern: impl Given<String>) -> Condition<E> {
                compare(self, Op::Like, as_written(pattern.given()))
            }

            /// It follows `pattern`, taken as written, whatever the case.
            pub fn ilike(self, pattern: impl Given<String>) -> Condition<E> {
                compare(self, Op::ILike, as_written(pattern.given()))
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
