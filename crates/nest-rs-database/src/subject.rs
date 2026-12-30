//! [`Subject`] — an entity as a value, which a rule names.

use std::marker::PhantomData;

/// The entity `E` as a value, `Post` beside the struct `Post`: what a rule on its rows names.
pub struct Subject<E>(PhantomData<fn() -> E>);

impl<E> Subject<E> {
    /// The one `#[entity]` alone writes.
    #[doc(hidden)]
    pub const fn __nestrs_named() -> Self {
        Self(PhantomData)
    }
}

impl<E> Clone for Subject<E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<E> Copy for Subject<E> {}
