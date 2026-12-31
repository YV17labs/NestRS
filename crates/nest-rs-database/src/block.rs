//! [`Block`] — a unit, or a block of one, that can be undone: what it hears is known in it alone until it
//! is kept.

use std::iter;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};

use nest_rs_core::__private::ExtendedContext;
use nest_rs_core::{AmbientValue, Continuation, ambient};

use crate::readable_rows::RowNotes;

/// One, as it runs or once it ended.
#[derive(Default)]
pub(crate) struct Block {
    around: Within,
    /// Whether what it wrote is kept, once it ended.
    kept: OnceLock<bool>,
}

/// A batch reads on the pool, outside every block, and what opens a unit of its own opens its own; an
/// answer is resolved in the unit that dispatched it.
impl AmbientValue for Block {
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        let goes_on = matches!(
            into,
            Continuation::Body | Continuation::Task | Continuation::Commit
        );
        goes_on.then_some(self)
    }
}

/// The block something is heard in, or none, outside every one.
#[derive(Clone, Default)]
pub(crate) struct Within(Option<Arc<Block>>);

impl Within {
    /// The one running here: what goes on past one that is undone hears for the one around it.
    pub(crate) fn here() -> Self {
        let mut here = Self(ambient::<Block>());
        while here.is_undone() {
            here = here
                .0
                .map_or_else(Self::default, |undone| undone.around.clone());
        }
        here
    }

    fn and_around(&self) -> impl Iterator<Item = &Arc<Block>> {
        iter::successors(self.0.as_ref(), |block| block.around.0.as_ref())
    }

    fn is_in(&self, block: &Arc<Block>) -> bool {
        (self.and_around()).any(|around| Arc::ptr_eq(around, block))
    }

    /// The innermost block it is in that runs still and `here` is not in: what is read there is not yet, or
    /// never, what `here` reads.
    pub(crate) fn beside(&self, here: &Self) -> Option<Self> {
        let mut blocks = self.and_around();
        let beside = blocks.find(|block| block.kept.get().is_none() && !here.is_in(block));
        beside.map(|block| Self(Some(Arc::clone(block))))
    }

    /// Whether each block it is in and `heard` is not runs still, beside `here` too.
    pub(crate) fn stays_beside(&self, heard: &Self, here: &Self) -> bool {
        let mut blocks = self.and_around().filter(|block| !heard.is_in(block));
        blocks.all(|block| block.kept.get().is_none() && !here.is_in(block))
    }

    /// That the commit everything it wrote waited for has landed.
    pub(crate) fn landed(&self) {
        for block in self.and_around() {
            block.kept.get_or_init(|| true);
        }
    }

    pub(crate) fn is_undone(&self) -> bool {
        (self.and_around()).any(|block| block.kept.get() == Some(&false))
    }
}

/// One that is open, undone where it is dropped before it settles.
pub(crate) struct OpenBlock(Arc<Block>);

impl OpenBlock {
    /// One in what runs here: a savepoint, or a transaction on the pool.
    pub(crate) fn here() -> Self {
        Self::inside(Within::here())
    }

    /// That of a unit in a transaction, inside none: its statements read nothing of what runs around it.
    pub(crate) fn transaction() -> Self {
        Self::inside(Within::default())
    }

    /// That of a unit on the pool, each statement of which is kept as it ends.
    pub(crate) fn on_the_pool() -> Self {
        let block = Self::transaction();
        block.settle(true);
        block
    }

    /// It, and the context of what runs in it, which carries `value` too.
    pub(crate) fn carrying<T: AmbientValue>(self, value: Arc<T>) -> (ExtendedContext, Self) {
        let context = ExtendedContext::with_both(value, Arc::clone(&self.0));
        (context, self)
    }

    fn inside(around: Within) -> Self {
        Self(Arc::new(Block {
            around,
            ..Block::default()
        }))
    }

    /// That it ended, and whether what it wrote is `kept`.
    pub(crate) fn settle(&self, kept: bool) {
        self.0.kept.get_or_init(|| kept);
    }
}

impl Drop for OpenBlock {
    fn drop(&mut self) {
        self.settle(false);
    }
}

/// Run `unit` in the block it `open`s, and answer that too, not settled yet. What it hears is of the
/// answer it runs in, or of its own where it runs in none.
pub(crate) fn undoable<F: Future>(
    open: fn() -> OpenBlock,
    unit: F,
) -> impl Future<Output = (F::Output, OpenBlock)> {
    Undoable {
        unit,
        open,
        opened: None,
    }
}

pin_project_lite::pin_project! {
    /// `unit`, polled in place in the block its first poll opens, and dropped before that is.
    struct Undoable<F> {
        #[pin]
        unit: F,
        open: fn() -> OpenBlock,
        opened: Option<(ExtendedContext, OpenBlock)>,
    }
}

impl<F: Future> Future for Undoable<F> {
    type Output = (F::Output, OpenBlock);

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        let opened = this.opened.take();
        let (context, block) = opened.unwrap_or_else(|| (this.open)().carrying(RowNotes::here()));
        match context.enter(|| this.unit.poll(cx)) {
            Poll::Ready(ran) => Poll::Ready((ran, block)),
            Poll::Pending => {
                *this.opened = Some((context, block));
                Poll::Pending
            }
        }
    }
}

#[cfg(all(test, feature = "postgres"))]
pub(crate) mod tests {
    use std::future::pending;

    use futures_util::poll;
    use nest_rs_core::{RequestContinuation, with_ambient};

    use super::*;
    use crate::readable_rows::readable_rows;

    impl Within {
        /// This, and a block that opens in it.
        pub(crate) fn opening(&self) -> (Self, OpenBlock) {
            let block = OpenBlock::inside(self.clone());
            (Self(Some(Arc::clone(&block.0))), block)
        }
    }

    #[tokio::test]
    async fn a_row_a_unit_opened_is_known_beside_it_once_it_is_kept() {
        let rows = || readable_rows().expect("a unit runs");
        let answer = with_ambient(Arc::<RowNotes>::default(), async {
            for (row, ended, known) in [
                (0, Some(true), Some(true)),
                (1, Some(false), Some(false)),
                (2, None, Some(false)),
            ] {
                let ((), block) = undoable(OpenBlock::here, async {
                    rows().told(row, true);
                    assert_eq!(rows().known(row), Some(true));
                })
                .await;
                assert_eq!(rows().known(row), Some(false), "it runs still");
                ended.into_iter().for_each(|kept| block.settle(kept));
                drop(block);
                assert_eq!(rows().known(row), known, "{ended:?}");
            }
            let mut cut = Box::pin(undoable(OpenBlock::here, async {
                rows().told(3, true);
                pending::<()>().await;
            }));
            assert!(poll!(cut.as_mut()).is_pending());
            drop(cut);
            assert_eq!(rows().known(3), Some(false));
        });
        answer.await;
    }

    /// What goes on past a block that is undone, a task it spawned, hears for the unit around it.
    #[tokio::test]
    async fn what_an_undone_block_leaves_running_hears_for_what_is_around_it() {
        let rows = || readable_rows().expect("a unit runs");
        let answer = with_ambient(Arc::<RowNotes>::default(), async {
            let task = || RequestContinuation::capture(Continuation::Task).expect("it crosses");
            let (task, block) = undoable(OpenBlock::here, async { task() }).await;
            block.settle(false);
            task.enter(|| rows().told(0, true));
            assert_eq!(rows().known(0), Some(true));
        });
        answer.await;
    }
}
