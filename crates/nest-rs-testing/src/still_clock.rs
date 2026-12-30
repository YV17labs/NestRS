//! [`StillClock`] — tokio's clock held still while real sockets are awaited.
//!
//! A paused clock jumps to the next timer whenever the runtime has nothing to
//! poll, and a byte on its way through a real socket is nothing to poll: every
//! wait would run out before its answer came. A blocking task under way holds
//! that jump off, so time moves only when a test says so: a sleep of
//! [`wait_until`](crate::wait_until) never ends there, and
//! [`until`](StillClock::until) waits in its place.

use std::panic::Location;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use nest_rs_core::Backoff;

/// How long a clock is held at most, in real time, so a test that hangs ends.
const HELD: Duration = Duration::from_secs(60);
/// Past the first wait of [`Backoff::RECONNECT`], jittered.
const PAST_FIRST_WAIT: Duration = Backoff::RECONNECT.first().saturating_mul(2);
/// How long a clock about to move stays still first, in real time: what a peer was seen to
/// send may cross the loopback after it.
const CROSSED: Duration = Duration::from_millis(50);
/// How long [`StillClock::until`] waits, in real time.
const WAITED: Duration = Duration::from_secs(30);

/// The clock of a test's runtime, held still until this is dropped, which leaves it paused.
pub struct StillClock {
    _held: Sender<()>,
}

impl StillClock {
    /// Hold the clock of this test's runtime, a current-thread one, until this
    /// is dropped.
    pub fn hold() -> Self {
        tokio::time::pause();
        let (held, dropped) = channel();
        // Ends with `held`, or past `HELD`.
        tokio::task::spawn_blocking(move || dropped.recv_timeout(HELD));
        Self { _held: held }
    }

    /// Move the clock by `by`, every timer it passes firing.
    pub async fn advance(&self, by: Duration) {
        tokio::time::advance(by).await;
    }

    /// Move the clock by `by`, a millisecond at a time: for what crosses a socket
    /// meanwhile, which the test cannot see.
    pub async fn pass(&self, by: Duration) {
        let past = tokio::time::Instant::now() + by;
        while tokio::time::Instant::now() < past {
            self.advance(Duration::from_millis(1)).await;
        }
    }

    /// Move the clock a millisecond at a time until `ready`, and answer how far
    /// it went: for a wait nothing on a socket ends.
    #[track_caller]
    pub fn advance_until(&self, ready: impl FnMut() -> bool) -> impl Future<Output = Duration> {
        let (asked_at, from) = (Location::caller(), tokio::time::Instant::now());
        async move {
            held(asked_at, ready, || {
                tokio::time::advance(Duration::from_millis(1))
            })
            .await;
            from.elapsed()
        }
    }

    /// What `work` ends in, the clock moving a millisecond at a time with nothing to wait for first.
    #[track_caller]
    pub fn elapse<T>(&self, work: impl Future<Output = T>) -> impl Future<Output = T> {
        self.elapse_once(|| true, work)
    }

    /// What `work` ends in, the clock still until `ready`, then moving a millisecond
    /// at a time: for a wait to run out once the peer it waits on has heard it.
    #[track_caller]
    pub fn elapse_once<T>(
        &self,
        ready: impl FnMut() -> bool,
        work: impl Future<Output = T>,
    ) -> impl Future<Output = T> {
        let (heard, never) = (self.until(ready), self.advance_until(|| false));
        async move {
            let elapsing = async {
                heard.await;
                let sent = Instant::now();
                while sent.elapsed() < CROSSED {
                    tokio::task::yield_now().await;
                }
                never.await
            };
            tokio::select! {
                biased;
                done = work => done,
                _ = elapsing => unreachable!("a condition that never holds ended a wait"),
            }
        }
    }

    /// What `connecting` ends in, `attempts` counting the refusals it said it retries:
    /// the clock is still until the first is said, passes the wait after it, and once the
    /// second is said runs out the budget.
    pub async fn retried<T>(
        &self,
        attempts: impl Fn() -> usize,
        connecting: impl Future<Output = T>,
    ) -> T {
        let (ended, ()) = tokio::join!(self.elapse_once(|| attempts() >= 2, connecting), async {
            self.until(|| attempts() >= 1).await;
            self.advance(PAST_FIRST_WAIT).await;
        });
        ended
    }

    /// Wait for `ready`, the clock still, failing at the caller's line past 30
    /// seconds of real time.
    #[track_caller]
    pub fn until(&self, ready: impl FnMut() -> bool) -> impl Future<Output = ()> {
        held(Location::caller(), ready, tokio::task::yield_now)
    }
}

/// `step` again and again until `ready`.
async fn held<S: Future<Output = ()>>(
    asked_at: &'static Location<'static>,
    mut ready: impl FnMut() -> bool,
    step: impl Fn() -> S,
) {
    let began = Instant::now();
    while !ready() {
        assert!(
            began.elapsed() < WAITED,
            "{asked_at}: what it waited for did not hold within {WAITED:?}"
        );
        step().await;
    }
}
