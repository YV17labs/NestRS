//! [`UnseenCommit`] — a commit whose answer its caller has not seen — and what reads those that some
//! work left so.

use std::cell::Cell;
use std::mem;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::thread::LocalKey;

thread_local! {
    /// How many commits this thread left unseen that a line says, and how many that none does. One
    /// is left so within the poll, or the drop, of what waited for it: whoever makes that poll tells
    /// its own by comparing the two sides of it.
    static LEFT: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// Whether nobody hears what the poll this thread makes answers.
    static UNHEARD: Cell<bool> = const { Cell::new(false) };
}

/// A commit, from its `COMMIT` sent until its caller is told: a driver holds one for as long as a unit
/// of work, or an atomic block, waits for it.
///
/// Dropped before that, as where its caller is cut, it leaves in doubt what it runs in: the unit of
/// work, and each attempt of a resilience policy, which nothing runs again.
///
/// ```
/// use nest_rs_database::UnseenCommit;
///
/// # #[nest_rs_core::main]
/// # async fn main() {
/// # let answer = std::future::ready(Some(Ok::<(), ()>(())));
/// let commit = UnseenCommit::sent();
/// match answer.await {
///     // Made or refused, its caller is told.
///     Some(_) => commit.answered(),
///     // The connection is gone, and nothing says whether it was made.
///     None => commit.lost(),
/// }
/// # }
/// ```
#[must_use = "dropped at once, it leaves its caller in doubt"]
#[derive(Debug)]
pub struct UnseenCommit(());

impl UnseenCommit {
    /// Its `COMMIT` is sent.
    pub const fn sent() -> Self {
        Self(())
    }

    /// Its caller is told that it was made, or refused.
    pub fn answered(self) {
        if !UNHEARD.get() {
            mem::forget(self);
        }
    }

    /// Nothing will say whether it was made, which the driver says in a line of its own.
    pub fn lost(self) {
        let (said, unsaid) = LEFT.get();
        LEFT.set((said.wrapping_add(1), unsaid));
        mem::forget(self);
    }
}

impl Drop for UnseenCommit {
    fn drop(&mut self) {
        let (said, unsaid) = LEFT.get();
        LEFT.set((said, unsaid.wrapping_add(1)));
    }
}

/// The commits some work left unseen, the worst last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Unseen {
    /// None: it was told of every one it made.
    #[default]
    Nothing,
    /// One that a line says is in doubt.
    Said,
    /// One nobody waited for, which no line says.
    Unsaid,
}

/// What `step` answers, one poll of some work or its drop, and the commits it left unseen.
pub fn watched<T>(step: impl FnOnce() -> T) -> (T, Unseen) {
    let before = LEFT.get();
    let answer = step();
    let after = LEFT.get();
    let unseen = if after.1 != before.1 {
        Unseen::Unsaid
    } else if after.0 != before.0 {
        Unseen::Said
    } else {
        Unseen::Nothing
    };
    (answer, unseen)
}

/// What `step` answers, one poll of some work whose answer nobody hears: a commit answered in it is
/// left unseen.
pub fn unheard<T>(step: impl FnOnce() -> T) -> T {
    raised(&UNHEARD, step)
}

/// What `step` answers with `flag` raised, left as it was once `step` ends or unwinds.
pub(crate) fn raised<T>(flag: &'static LocalKey<Cell<bool>>, step: impl FnOnce() -> T) -> T {
    struct Restored(&'static LocalKey<Cell<bool>>, bool);

    impl Drop for Restored {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }

    let _restored = Restored(flag, flag.replace(true));
    step()
}

pin_project_lite::pin_project! {
    /// `work`, its answer beside the commits it left unseen. A body installed in its unit's scope is
    /// one: that scope lets go of all the body holds in its last poll.
    pub(crate) struct Watched<F> {
        #[pin]
        work: F,
        unseen: Unseen,
    }
}

impl<F> Watched<F> {
    pub(crate) const fn new(work: F) -> Self {
        Self {
            work,
            unseen: Unseen::Nothing,
        }
    }
}

impl<F: Future> Future for Watched<F> {
    type Output = (F::Output, Unseen);

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        let (polled, unseen) = watched(|| this.work.poll(cx));
        *this.unseen = unseen.max(*this.unseen);
        polled.map(|answered| (answered, *this.unseen))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_tells_the_commits_it_left_unseen_and_none_left_before_or_beside_it() {
        /// How each commit of a step ends.
        #[derive(Clone, Copy, Debug)]
        enum Ends {
            Answered,
            Lost,
            Dropped,
        }

        drop(UnseenCommit::sent());
        for (commits, left) in [
            (&[][..], Unseen::Nothing),
            (&[Ends::Answered][..], Unseen::Nothing),
            (&[Ends::Lost][..], Unseen::Said),
            (&[Ends::Dropped][..], Unseen::Unsaid),
            (
                &[Ends::Dropped, Ends::Lost, Ends::Answered][..],
                Unseen::Unsaid,
            ),
        ] {
            let step = || {
                for ends in commits {
                    let commit = UnseenCommit::sent();
                    match ends {
                        Ends::Answered => commit.answered(),
                        Ends::Lost => commit.lost(),
                        Ends::Dropped => drop(commit),
                    }
                }
            };
            assert_eq!(watched(step).1, left, "{commits:?}");
            // What is around it is told the same.
            assert_eq!(watched(|| watched(step)).1, left, "{commits:?}");
        }
    }
}
