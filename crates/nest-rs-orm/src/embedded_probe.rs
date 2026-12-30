//! [`EmbeddedProbe`] — whether two embedded relations add the same to a row, asked of the compiler,
//! so that neither a path nor an alias tells them apart.

use std::marker::PhantomData;

/// What two relations of an entity add to a row of it.
///
/// [`told_apart`](Self::told_apart) has an inherent arm, which method resolution prefers and which
/// is there for one type twice, and [`EmbeddedProbeFallback`]'s for two.
pub struct EmbeddedProbe<A, B>(PhantomData<fn() -> (A, B)>);

impl<A, B> EmbeddedProbe<A, B> {
    /// The probe the expansion asks.
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T> EmbeddedProbe<T, T> {
    /// Refused, by a bound no type meets.
    pub fn told_apart(&self)
    where
        T: AddedOnce,
    {
    }
}

/// What two types answer.
pub trait EmbeddedProbeFallback {
    /// Nothing to refuse.
    fn told_apart(&self) {}
}

impl<A, B> EmbeddedProbeFallback for EmbeddedProbe<A, B> {}

/// What two embedded relations that add the same must be, and none is: exchanged, they would go out
/// one under the name of the other.
#[diagnostic::on_unimplemented(
    message = "two embedded relations add a `{Self}`, which a row read with them cannot tell apart",
    label = "another relation above adds the same",
    note = "name each in a DTO"
)]
pub trait AddedOnce {}
