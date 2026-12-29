//! [`RowProbe`]: whether a type a dispatched method answers is a row, asked of the
//! compiler where the method is declared, so a `Model` no `#[expose]` decorates
//! crosses no wire whatever it derives and whatever holds it.
//!
//! An edge's impl half asks of each type its method's answer spells
//! (`Json<Vec<secret::Model>>` asks of `Json<…>`, `Vec<…>` and `secret::Model`), then
//! opens each as deep as it [`Holds`] another, so a row behind an alias is met too.
//! Each question has an inherent arm, which method resolution prefers, and
//! [`RowProbeFallback`]'s: [`answered`](RowProbe::answered) exists only for a
//! `sea_orm::ModelTrait`, and its bound names the fix. A build without `sea-orm` holds
//! no row, and the fallback answers alone.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

/// One type a dispatched method answers on `Edge`, for the compiler to be asked whether
/// it is a row.
pub struct RowProbe<T: ?Sized, Edge>(PhantomData<fn() -> (*const T, Edge)>);

impl<T: ?Sized, Edge> RowProbe<T, Edge> {
    /// The probe the expansion asks.
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T: ?Sized, Edge> Default for RowProbe<T, Edge> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: ?Sized + Holds<Edge>, Edge> RowProbe<T, Edge> {
    /// The probe of what it holds.
    pub fn held(&self) -> RowProbe<T::Held, Edge> {
        RowProbe::new()
    }
}

#[cfg(feature = "seaorm")]
impl<T: sea_orm::ModelTrait, Edge> RowProbe<T, Edge> {
    /// A row: refused, by a bound no type meets.
    pub fn answered(&self)
    where
        T: CrossesAWire,
    {
    }
}

/// What every type that is no row, or holds nothing, answers.
pub trait RowProbeFallback {
    /// The edge it is answered on.
    type Edge;

    /// Not a row: nothing to refuse.
    fn answered(&self) {}

    /// Nothing held: nothing more to ask.
    fn held(&self) -> RowProbe<(), Self::Edge> {
        RowProbe::new()
    }
}

impl<T: ?Sized, Edge> RowProbeFallback for RowProbe<T, Edge> {
    type Edge = Edge;
}

/// A type an answer reaches the wire through, and what it holds there. `Edge`, its view, is
/// what lets an edge say so of a wrapper no crate of ours declares.
pub trait Holds<Edge> {
    /// What it holds.
    type Held: ?Sized;
}

macro_rules! holds {
    ($([$($params:tt)*] $holder:ty => $held:ty;)*) => {$(
        impl<$($params)*, Edge> Holds<Edge> for $holder {
            type Held = $held;
        }
    )*};
}

holds! {
    [T] Option<T> => T;
    [T, E] Result<T, E> => T;
    [T] Vec<T> => T;
    [T] VecDeque<T> => T;
    [T] [T] => T;
    [T, const N: usize] [T; N] => T;
    [T: ?Sized] Box<T> => T;
    [T: ?Sized] Arc<T> => T;
    [T: ?Sized] &'static T => T;
    [P] Pin<P> => P;
    [K, V, S] HashMap<K, V, S> => V;
    [K, V] BTreeMap<K, V> => V;
    [A, T] (A, T) => T;
    [A, B, T] (A, B, T) => T;
    [A, B, C, T] (A, B, C, T) => T;
}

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
    use super::{RowProbe, RowProbeFallback as _};

    #[test]
    fn a_type_that_is_no_row_answers_through_the_fallback() {
        RowProbe::<Vec<String>, ()>::new().answered();
        RowProbe::<str, ()>::new().answered();
    }

    #[test]
    fn a_type_is_opened_as_deep_as_it_holds_another() {
        type Answer = Result<(u16, Vec<Option<Box<str>>>), String>;

        let opened: RowProbe<str, ()> = RowProbe::<Answer, ()>::new()
            .held()
            .held()
            .held()
            .held()
            .held();
        let _: RowProbe<(), ()> = opened.held();
    }
}
