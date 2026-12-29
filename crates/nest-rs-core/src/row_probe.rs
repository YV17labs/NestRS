//! [`RowProbe`]: whether a type a dispatched method answers is a row, asked of the
//! compiler where the method is declared, so a `Model` no `#[expose]` decorates
//! crosses no wire whatever it derives and whatever holds it.
//!
//! An edge's impl half asks of each type its method's answer spells
//! (`Json<Vec<secret::Model>>` asks of `Json<…>`, `Vec<…>` and `secret::Model`), then of
//! each type it [`Holds`], one after the other, so a row behind an alias is met too.
//! Each question has an inherent arm, which method resolution prefers, and
//! [`RowProbeFallback`]'s: [`answered`](RowProbe::answered) exists only for a
//! `sea_orm::ModelTrait`, and its bound names the fix. A build without `sea-orm` holds
//! no row, and the fallback answers alone.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, LinkedList, VecDeque};
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

/// One type a dispatched method answers on `Edge`, for the compiler to be asked whether
/// it is a row, and the types still to ask of after it.
pub struct RowProbe<T: ?Sized, Edge, Left = ()>(
    PhantomData<fn() -> (*const T, Edge)>,
    PhantomData<fn() -> Left>,
);

impl<T: ?Sized, Edge> RowProbe<T, Edge> {
    /// The probe the expansion asks.
    pub const fn new() -> Self {
        Self(PhantomData, PhantomData)
    }
}

impl<T: ?Sized, Edge> Default for RowProbe<T, Edge> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: ?Sized + Holds<Edge>, Edge, Left> RowProbe<T, Edge, Left> {
    /// The probe of what it holds.
    pub fn next(&self) -> RowProbe<T::Held, Edge, T::Beside<Left>> {
        RowProbe(PhantomData, PhantomData)
    }
}

#[cfg(feature = "seaorm")]
impl<T: sea_orm::ModelTrait, Edge, Left> RowProbe<T, Edge, Left> {
    /// A row: refused, by a bound no type meets.
    pub fn answered(&self)
    where
        T: CrossesAWire,
    {
    }
}

/// What every type that is no row, or holds nothing, answers.
pub trait RowProbeFallback {
    /// The probe of the first type still to ask of.
    type Next;

    /// Not a row: nothing to refuse.
    fn answered(&self) {}

    /// Nothing held: what is still to ask of.
    fn next(&self) -> Self::Next;
}

impl<T: ?Sized, Edge> RowProbeFallback for RowProbe<T, Edge> {
    type Next = RowProbe<(), Edge>;

    fn next(&self) -> Self::Next {
        RowProbe(PhantomData, PhantomData)
    }
}

impl<T: ?Sized, Edge, First: ?Sized, Left> RowProbeFallback
    for RowProbe<T, Edge, AndThen<First, Left>>
{
    type Next = RowProbe<First, Edge, Left>;

    fn next(&self) -> Self::Next {
        RowProbe(PhantomData, PhantomData)
    }
}

/// `First` to ask of, then `Left`.
pub struct AndThen<First: ?Sized, Left>(PhantomData<fn() -> (Left, *const First)>);

/// A type an answer reaches the wire through, and what it holds there. `Edge`, its view, is
/// what lets an edge say so of a wrapper no crate of ours declares.
pub trait Holds<Edge> {
    /// What it holds, the first where it holds several.
    type Held: ?Sized;

    /// The others it holds, ahead of what is `Left` to ask of.
    type Beside<Left>;
}

macro_rules! holds {
    ($([$($params:tt)*] $holder:ty => $held:ty;)*) => {$(
        impl<$($params)*, Edge> Holds<Edge> for $holder {
            type Held = $held;
            type Beside<Left> = Left;
        }
    )*};
}

holds! {
    [T] Option<T> => T;
    [T, E] Result<T, E> => T;
    [T] Vec<T> => T;
    [T] VecDeque<T> => T;
    [T] LinkedList<T> => T;
    [T] BTreeSet<T> => T;
    [T, S] HashSet<T, S> => T;
    [T] [T] => T;
    [T, const N: usize] [T; N] => T;
    [T: ?Sized] Box<T> => T;
    [T: ?Sized] Arc<T> => T;
    [T: ?Sized + ToOwned] Cow<'static, T> => T;
    [T: ?Sized] &'static T => T;
    [P] Pin<P> => P;
    [K, V, S] HashMap<K, V, S> => V;
    [K, V] BTreeMap<K, V> => V;
}

/// Each member of a tuple is asked: a row may be any of them.
macro_rules! tuples_hold {
    ($held:ident $($beside:ident)*) => {
        impl<$held, $($beside,)* Edge> Holds<Edge> for ($held, $($beside,)*) {
            type Held = $held;
            type Beside<Left> = tuples_hold!(@left $($beside)*);
        }
        tuples_hold!($($beside)*);
    };
    () => {};
    (@left $first:ident $($beside:ident)*) => {
        AndThen<$first, tuples_hold!(@left $($beside)*)>
    };
    (@left) => { Left };
}

tuples_hold!(A B C D F G H I);

/// What a type a dispatched method answers must be when it is a `Model`, and
/// none is: a row holds every column of its table.
#[diagnostic::on_unimplemented(
    message = "a row crosses no wire: `{Self}` holds every column of its table, the ones no reply answers included",
    label = "this answers a `Model`",
    note = "answer the type `#[expose]` builds from the row (`From<&Model>`), or a DTO naming the columns it answers: a derive on a `Model` opens no wire"
)]
pub trait CrossesAWire {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_that_is_no_row_answers_through_the_fallback() {
        RowProbe::<Vec<String>, ()>::new().answered();
        RowProbe::<str, ()>::new().answered();
    }

    #[test]
    fn a_type_is_opened_as_deep_as_it_holds_another() {
        type Answer = Result<Vec<Option<Box<str>>>, String>;

        let row = RowProbe::<Answer, ()>::new();
        let row: RowProbe<str, ()> = row.next().next().next().next();
        let _: RowProbe<(), ()> = row.next();
    }

    #[test]
    fn each_member_of_a_tuple_is_asked_one_after_the_other() {
        type Answer = Vec<(Option<i8>, (i16, Cow<'static, str>), BTreeSet<i32>)>;

        let row: RowProbe<(Option<i8>, _, _), (), _> = RowProbe::<Answer, ()>::new().next();
        let row: RowProbe<i8, (), _> = row.next().next();
        let row: RowProbe<i16, (), _> = row.next().next();
        let row: RowProbe<str, (), _> = row.next().next();
        let row: RowProbe<i32, ()> = row.next().next();
        let _: RowProbe<(), ()> = row.next();
    }
}
