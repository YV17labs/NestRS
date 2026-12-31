use std::pin::Pin;
#[cfg(feature = "postgres")]
use std::sync::Arc;
use std::task::{Context, Poll};

#[cfg(feature = "postgres")]
use crate::readable_rows::{ReadableRows, now, running};

/// A unit, or a block of one, that can be undone: but where it is kept, the rows that became readable
/// since it opened are forgotten, as where it is dropped before it ends.
pub(crate) struct BlockNotes {
    /// The rows of the answer it opened in, and when.
    #[cfg(feature = "postgres")]
    opened: Option<(Arc<ReadableRows>, u64)>,
}

impl BlockNotes {
    /// Those of what opens here.
    pub(crate) fn open() -> Self {
        Self {
            #[cfg(feature = "postgres")]
            opened: running().map(|rows| (rows, now())),
        }
    }

    /// That it ended, and whether what it wrote is `kept`.
    pub(crate) fn settle(&mut self, kept: bool) {
        #[cfg(feature = "postgres")]
        if let Some((rows, opened)) = self.opened.take().filter(|_| !kept) {
            rows.undo(opened);
        }
        #[cfg(not(feature = "postgres"))]
        let _ = kept;
    }
}

impl Drop for BlockNotes {
    fn drop(&mut self) {
        self.settle(false);
    }
}

/// Run `unit` as one that can be undone, and answer its notes too. It learns with the answer it runs in,
/// or for its own where it runs in none.
pub(crate) fn noted<F: Future>(unit: F) -> impl Future<Output = (F::Output, BlockNotes)> {
    let noted = Noted { unit, notes: None };
    #[cfg(feature = "postgres")]
    let noted = nest_rs_core::__private::with_ambient_from(|| running().unwrap_or_default(), noted);
    noted
}

pin_project_lite::pin_project! {
    /// `unit`, polled in place, and dropped before its notes are.
    struct Noted<F> {
        #[pin]
        unit: F,
        notes: Option<BlockNotes>,
    }
}

impl<F: Future> Future for Noted<F> {
    type Output = (F::Output, BlockNotes);

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        let notes = this.notes.take().unwrap_or_else(BlockNotes::open);
        match this.unit.poll(cx) {
            Poll::Ready(ran) => Poll::Ready((ran, notes)),
            Poll::Pending => {
                *this.notes = Some(notes);
                Poll::Pending
            }
        }
    }
}

#[cfg(all(test, feature = "postgres"))]
mod tests {
    use std::future::pending;

    use futures_util::{FutureExt, poll};
    use nest_rs_core::with_ambient;

    use super::*;

    #[tokio::test]
    async fn a_unit_forgets_the_row_it_opened_unless_it_is_kept() {
        let rows = Arc::<ReadableRows>::default();
        let running = with_ambient(Arc::clone(&rows), async {
            for (row, ended, known) in [
                (0, Some(true), Some(true)),
                (1, Some(false), None),
                (2, None, None),
            ] {
                let ((), mut notes) = noted(async { rows.told(row, true) }).await;
                assert_eq!(rows.known(row), Some(true));
                ended.into_iter().for_each(|kept| notes.settle(kept));
                drop(notes);
                assert_eq!(rows.known(row), known, "{ended:?}");
            }
            let mut cut = Box::pin(noted(async {
                rows.told(3, true);
                pending::<()>().await;
            }));
            assert!(poll!(cut.as_mut()).is_pending());
            assert_eq!(rows.known(3), Some(true));
            drop(cut);
            assert_eq!(rows.known(3), None);
        });
        running.await;
    }

    #[tokio::test]
    async fn a_unit_learns_with_the_answer_it_first_runs_in_or_for_its_own() {
        let unit = || noted(async { running().expect("those of an answer") }).map(|(rows, _)| rows);
        let (one, made) = (unit().await, unit());
        assert!(!Arc::ptr_eq(&one, &unit().await));
        let answer = Arc::<ReadableRows>::default();
        let learnt = with_ambient(Arc::clone(&answer), made).await;
        assert!(Arc::ptr_eq(&learnt, &answer));
    }
}
