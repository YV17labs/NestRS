//! Not API: every receipt handle the consumer received, by queue, so the
//! crate's own suite can lapse a lease — set its visibility to zero — the way
//! a dead worker's lapses.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

static HELD: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

/// Keep `handle`, received from `queue`.
pub(crate) fn track(queue: &str, handle: &str) {
    HELD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .entry(queue.to_owned())
        .or_default()
        .push(handle.to_owned());
}

/// Every receipt handle received from `queue` so far.
pub fn held(queue: &str) -> Vec<String> {
    HELD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|held| held.get(queue).cloned())
        .unwrap_or_default()
}

/// Forget every handle received from `queue`.
pub fn forget(queue: &str) {
    if let Some(held) = HELD.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        held.remove(queue);
    }
}
