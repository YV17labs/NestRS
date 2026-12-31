//! [`AnswersApart`] — answers of their own inside a unit that lives on: each knows of its rows what the
//! database said for it alone, and what SeaORM's was refused in the whole unit.

use std::task::Poll;

use nest_rs_core::__private::ExtendedContext;

use crate::readable_rows::ReadableRows;

/// Run `fut`, an answer of its own.
pub fn answered_apart<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    nest_rs_core::__private::with_ambient_from(ReadableRows::apart, fut)
}

/// The items of a stream a unit answers with, each an answer of its own: what the next one is made
/// under, from its first poll.
#[derive(Default)]
pub struct AnswersApart {
    next: Option<ExtendedContext>,
}

impl AnswersApart {
    /// Run `step` as part of the next one.
    pub fn enter<R>(&mut self, step: impl FnOnce() -> R) -> R {
        let apart = || ExtendedContext::with(ReadableRows::apart());
        self.next.get_or_insert_with(apart).enter(step)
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

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Arc;

    use nest_rs_core::with_ambient;

    use super::*;
    use crate::readable_rows::{AskedRow, readable_rows};

    /// SeaORM takes for readable a row nobody refused, so a refusal is the whole unit's: one a handler
    /// was told of a row an event shows, or one event of a row the next shows.
    #[tokio::test]
    async fn a_refusal_of_seaorms_is_known_to_each_answer_of_a_unit() {
        let row = |key: &str| AskedRow {
            ability: 1,
            entity: TypeId::of::<()>(),
            key: key.to_owned(),
        };
        let refused = |key: &str| readable_rows().is_some_and(|rows| rows.refuses(&row(key)));
        let refuse = |key: &str| {
            let rows = readable_rows().expect("a unit runs");
            rows.keep_asked(row(key), false);
        };
        let unit = with_ambient(Arc::<ReadableRows>::default(), async {
            refuse("handler");
            let mut events = AnswersApart::default();
            let known = events.poll(|| {
                let known = refused("handler");
                refuse("event");
                Poll::Ready(known)
            });
            assert_eq!(known, Poll::Ready(true));
            assert!(events.enter(|| refused("event")));
            assert!(answered_apart(async { refused("event") }).await);
        });
        unit.await;
    }
}
