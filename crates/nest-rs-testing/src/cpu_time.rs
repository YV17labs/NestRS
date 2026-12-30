//! The clock a test reads a cost on.

use std::time::Duration;

/// The CPU time this thread has run. A thread waiting for a core accrues none,
/// so a cost read on it holds however loaded the machine is; a current-thread
/// runtime runs every task on it.
#[expect(unsafe_code, reason = "std has no thread CPU clock")]
pub fn thread_cpu_time() -> Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid `timespec` the call only writes.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    assert_eq!(read, 0, "the thread's CPU clock reads");
    Duration::new(
        u64::try_from(now.tv_sec).expect("a CPU time is not negative"),
        u32::try_from(now.tv_nsec).expect("nanoseconds below a second"),
    )
}

/// Assert that `cost`, the [`thread_cpu_time`] some work on so many items took,
/// grows with their count: sixteen times the items cost under 64 times as much,
/// where a pass over them all for each would cost 256.
#[track_caller]
pub fn assert_linear(items: usize, mut cost: impl FnMut(usize) -> Duration) {
    // The first run also pays for what the next ones reuse.
    cost(items);
    let (few, many) = (cost(items), cost(items * 16));
    assert!(
        many < few * 64,
        "{items} items took {few:?}, sixteen times as many {many:?}"
    );
}
