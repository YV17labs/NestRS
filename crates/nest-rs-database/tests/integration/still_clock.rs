//! [`StillClock`] — tokio's clock held still while real sockets are awaited.
//!
//! A paused clock jumps to the next timer whenever the runtime has nothing to
//! poll, and a byte on its way through a real socket is nothing to poll: every
//! wait would run out before its answer came. A task that always yields keeps
//! the runtime busy, so time moves only when a test says so. It keeps the
//! runtime busy for `nest_rs_testing::wait_until` too, which sleeps on that same
//! clock: [`until`](StillClock::until) waits in its place.

use std::panic::Location;
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;

/// How long a clock is held at most, in real time, so a test that hangs ends.
const HELD: Duration = Duration::from_secs(60);
/// How long [`StillClock::until`] waits, in real time.
const WAITED: Duration = Duration::from_secs(30);

pub(crate) struct StillClock(JoinHandle<()>);

impl StillClock {
    /// Hold the clock of this test's runtime, a current-thread one, until this
    /// is dropped.
    pub(crate) fn hold() -> Self {
        tokio::time::pause();
        let began = Instant::now();
        Self(tokio::spawn(async move {
            while began.elapsed() < HELD {
                tokio::task::yield_now().await;
            }
        }))
    }

    /// Move the clock by `by`, every timer it passes firing.
    pub(crate) async fn advance(&self, by: Duration) {
        tokio::time::advance(by).await;
    }

    /// Move the clock a millisecond at a time until `ready`, and answer how far
    /// it went: for a wait nothing on a socket ends.
    #[track_caller]
    pub(crate) fn advance_until(
        &self,
        ready: impl FnMut() -> bool,
    ) -> impl Future<Output = Duration> {
        let (asked_at, from) = (Location::caller(), tokio::time::Instant::now());
        async move {
            held(asked_at, ready, || {
                tokio::time::advance(Duration::from_millis(1))
            })
            .await;
            from.elapsed()
        }
    }

    /// Wait for `ready`, the clock still, failing at the caller's line past 30
    /// seconds of real time.
    #[track_caller]
    pub(crate) fn until(&self, ready: impl FnMut() -> bool) -> impl Future<Output = ()> {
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

impl Drop for StillClock {
    fn drop(&mut self) {
        self.0.abort();
    }
}
