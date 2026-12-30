//! The wait for the work a commit released, for as long as its caller has time.

use std::future::{pending, poll_fn};
use std::pin::pin;
use std::task::Poll;

use tokio::time::{Instant, sleep_until};

use crate::target::ORM;
use crate::unseen_commit::UnseenCommit;

/// Wait for `ran`, the end of the work [`after_commit`](crate::after_commit) held for a commit that
/// was answered, for as long as its caller has time: until `deadline`, a unit's own, and until the
/// deadline of the unit of work it runs in. That work runs on past it, so a slow listener never
/// turns what was committed into a failure.
///
/// `transport` names that caller in the line saying so, as it does in the driver's others. Dropped
/// before it ends, it leaves its caller in doubt, as an [`UnseenCommit`] does: nothing told it.
pub async fn wait_for_held_work(
    ran: impl Future,
    deadline: Option<Instant>,
    transport: &'static str,
) {
    let commit = UnseenCommit::sent();
    let mut ran = pin!(ran);
    let around = nest_rs_core::__private::deadline();
    let until = deadline.into_iter().chain(around).min();
    let mut cut = pin!(async {
        match until {
            Some(until) => sleep_until(until).await,
            None => pending().await,
        }
    });
    let ran = poll_fn(|cx| {
        if ran.as_mut().poll(cx).is_ready() {
            return Poll::Ready(true);
        }
        // Read on the clock too: an edge arms a timer of its own for that instant, which may wake
        // this first.
        let over = until.is_some_and(|until| Instant::now() >= until);
        match over {
            true => Poll::Ready(false),
            false => cut.as_mut().poll(cx).map(|()| false),
        }
    });
    if !ran.await {
        tracing::debug!(
            target: ORM,
            transport,
            "after-commit work outlived the time its caller had",
        );
    }
    commit.answered();
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_util::poll;

    use super::*;

    /// Whoever cuts its caller at that instant may be woken by a timer of its own first.
    #[tokio::test(start_paused = true)]
    async fn the_wait_is_over_by_the_clock_before_its_own_timer_rings() {
        let until = Instant::now() + Duration::from_secs(1);
        let mut waiting = pin!(wait_for_held_work(pending::<()>(), Some(until), "queue"));
        assert!(poll!(waiting.as_mut()).is_pending());
        // Its first poll moves the clock, and yields before any timer rings.
        let mut moving = pin!(tokio::time::advance(Duration::from_secs(1)));
        assert!(poll!(moving.as_mut()).is_pending());
        assert!(poll!(waiting.as_mut()).is_ready());
    }
}
