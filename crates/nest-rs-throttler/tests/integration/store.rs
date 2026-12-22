//! Counting behaviour of [`InMemoryThrottlerStore`] (`src/store.rs`) keyed by client.

use std::time::Duration;

use nest_rs_throttler::{InMemoryThrottlerStore, Throttle};

#[test]
fn distinct_keys_have_independent_windows() {
    let store = InMemoryThrottlerStore::new();
    let limit = Throttle::new(1, Duration::from_secs(60));

    assert!(store.hit("alice", limit).allowed);
    assert!(store.hit("bob", limit).allowed);
    assert!(!store.hit("alice", limit).allowed);
}

#[test]
fn retry_after_is_within_the_configured_window_when_denied() {
    let store = InMemoryThrottlerStore::new();
    let limit = Throttle::new(1, Duration::from_secs(30));

    assert!(store.hit("k", limit).allowed);
    let denied = store.hit("k", limit);
    assert!(!denied.allowed);
    assert!(
        denied.retry_after <= Duration::from_secs(30),
        "retry_after must not exceed the window: {:?}",
        denied.retry_after,
    );
}
