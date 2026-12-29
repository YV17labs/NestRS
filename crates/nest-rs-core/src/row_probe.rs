//! [`RowProbe`]: whether a type a dispatched method answers is a row, asked of the
//! compiler where the method is declared, so a `Model` no `#[expose]` decorates
//! crosses no wire whatever it derives and whatever holds it.
//!
//! An edge's impl half asks of each type its method's answer spells
//! (`Json<Vec<secret::Model>>` asks of `Json<…>`, `Vec<…>` and `secret::Model`), then
//! opens each and what it [`Holds`], one type at a time, so a row behind an alias is met
//! too: what is still to be asked travels in the probe, a tuple's other members first.
//! Each question has an inherent arm, which method resolution prefers, and
//! [`RowProbeFallback`]'s: [`answered`](RowProbe::answered) exists only for a
//! `sea_orm::ModelTrait`, and its bound names the fix. A build without `sea-orm` holds
//! no row, and the fallback answers alone.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet, LinkedList, VecDeque};
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

/// One type a dispatched method answers on `Edge`, for the compiler to be asked whether
/// it is a row, and the probe of what is asked after it.
pub struct RowProbe<T: ?Sized, Edge, Rest = Asked>(PhantomData<fn(*const T, Edge, Rest)>);

/// The probe once every type was asked.
#[derive(Default)]
pub struct Asked;

impl<T: ?Sized, Edge> RowProbe<T, Edge> {
    /// The probe the expansion asks.
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: ?Sized, Edge, Rest> Default for RowProbe<T, Edge, Rest> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<T: ?Sized + Holds<Edge>, Edge, Rest: Default> RowProbe<T, Edge, Rest> {
    /// The probe of what it holds, then of the rest.
    pub fn next(&self) -> T::Held<Rest> {
        Default::default()
    }
}

#[cfg(feature = "seaorm")]
impl<T: sea_orm::ModelTrait, Edge, Rest> RowProbe<T, Edge, Rest> {
    /// A row: refused, by a bound no type meets.
    pub fn answered(&self)
    where
        T: CrossesAWire,
    {
    }
}

/// What every type that is no row, or holds nothing, answers.
pub trait RowProbeFallback {
    /// The probe of what is asked after it.
    type Rest: Default;

    /// Not a row: nothing to refuse.
    fn answered(&self) {}

    /// Nothing held: the rest is asked.
    fn next(&self) -> Self::Rest {
        Default::default()
    }
}

impl<T: ?Sized, Edge, Rest: Default> RowProbeFallback for RowProbe<T, Edge, Rest> {
    type Rest = Rest;
}

impl RowProbeFallback for Asked {
    type Rest = Self;
}

/// A type an answer reaches the wire through, and what it holds there. `Edge`, its view, is
/// what lets an edge say so of a wrapper no crate of ours declares.
pub trait Holds<Edge> {
    /// The probe of what it holds, then `Rest`: a [`RowProbe`] of each type, one in another.
    type Held<Rest: Default>: Default;
}

macro_rules! holds {
    ($([$($params:tt)*] $holder:ty => $($held:ty),+;)*) => {$(
        impl<$($params)*, Edge> Holds<Edge> for $holder {
            type Held<Rest: Default> = holds!(@asked $($held),+);
        }
    )*};
    (@asked) => { Rest };
    (@asked $first:ty $(, $rest:ty)*) => { RowProbe<$first, Edge, holds!(@asked $($rest),*)> };
}

macro_rules! tuples_hold {
    ($($member:ident)+) => {
        holds! { [$($member),+] ($($member,)+) => $($member),+; }
        tuples_hold!(@shorter $($member)+);
    };
    (@shorter $last:ident) => {};
    (@shorter $first:ident $($member:ident)+) => { tuples_hold!($($member)+); };
}

holds! {
    [T] Option<T> => T;
    [T, E] Result<T, E> => T, E;
    [T] Vec<T> => T;
    [T] VecDeque<T> => T;
    [T] LinkedList<T> => T;
    [T] BinaryHeap<T> => T;
    [T] BTreeSet<T> => T;
    [T, S] HashSet<T, S> => T;
    [T] [T] => T;
    [T, const N: usize] [T; N] => T;
    [T: ?Sized] Box<T> => T;
    [T: ?Sized] Arc<T> => T;
    [T: ?Sized] &'static T => T;
    [T: ?Sized + ToOwned] Cow<'static, T> => T;
    [P] Pin<P> => P;
    [K, V, S] HashMap<K, V, S> => V;
    [K, V] BTreeMap<K, V> => V;
}

// The longest serde writes.
tuples_hold!(T1 T2 T3 T4 T5 T6 T7 T8 T9 T10 T11 T12 T13 T14 T15 T16);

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
    use super::{Asked, RowProbe, RowProbeFallback as _};

    #[test]
    fn a_type_that_is_no_row_answers_through_the_fallback() {
        RowProbe::<Vec<String>, ()>::new().answered();
        RowProbe::<str, ()>::new().answered();
    }

    #[test]
    fn every_type_an_answer_holds_is_asked_in_turn() {
        type Then<T, Rest = Asked> = RowProbe<T, (), Rest>;
        type Texts = Vec<Box<str>>;
        type Counted = Then<u16, Then<String>>;

        let texts: Then<Texts, Counted> = RowProbe::<Result<(Texts, u16), String>, ()>::new()
            .next()
            .next();
        let text: Then<str, Counted> = texts.next().next();
        let counted: Counted = text.next();
        let error: Then<String> = counted.next();
        let _: Asked = error.next().next();
    }
}
