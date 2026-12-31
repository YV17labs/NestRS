//! [`AnswersApart`] — answers of their own inside a unit that lives on: each knows of its rows what the
//! database said for it alone.

#[cfg(feature = "postgres")]
use std::sync::Arc;
use std::task::Poll;

#[cfg(feature = "postgres")]
use nest_rs_core::__private::ExtendedContext;

#[cfg(feature = "postgres")]
use crate::readable_rows::ReadableRows;

/// Run `fut`, an answer of its own.
pub fn answered_apart<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    #[cfg(feature = "postgres")]
    let fut = nest_rs_core::__private::with_ambient_from(Arc::<ReadableRows>::default, fut);
    fut
}

/// The items of a stream a unit answers with, each an answer of its own: what the next one is made
/// under, from its first poll.
#[derive(Default)]
pub struct AnswersApart {
    #[cfg(feature = "postgres")]
    next: Option<ExtendedContext>,
}

impl AnswersApart {
    /// Run `step` as part of the next one.
    pub fn enter<R>(&mut self, step: impl FnOnce() -> R) -> R {
        #[cfg(feature = "postgres")]
        let step = || {
            let apart = || ExtendedContext::with(Arc::<ReadableRows>::default());
            self.next.get_or_insert_with(apart).enter(step)
        };
        step()
    }

    /// `poll`, which polls for the next one.
    pub fn poll<T>(&mut self, poll: impl FnOnce() -> Poll<T>) -> Poll<T> {
        let polled = self.enter(poll);
        if polled.is_ready() {
            *self = Self::default();
        }
        polled
    }
}
