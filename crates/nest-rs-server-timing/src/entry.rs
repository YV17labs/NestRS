use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use crate::metric_name::MetricName;

/// One Server-Timing entry: name, optional `desc`, duration.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The metric name (the `name` token in the `Server-Timing` header).
    pub name: MetricName,
    /// Optional description, rendered as a tooltip in browser DevTools.
    pub desc: Option<String>,
    /// The measured duration, emitted as `dur=<ms>`.
    pub dur: Duration,
}

/// Per-request accumulator. Pull it from request extensions to record sub-step
/// durations. The interceptor always appends a final `total;dur=X`, so calling
/// `record` is optional.
#[derive(Clone, Default)]
pub struct Timings {
    inner: Arc<Mutex<Vec<Entry>>>,
}

impl Timings {
    /// Record a named sub-step duration for this request.
    pub fn record(&self, name: MetricName, dur: Duration) {
        self.push(name, None, dur);
    }

    /// `desc` disambiguates entries sharing a name in DevTools (rendered as a
    /// tooltip).
    pub fn record_with_desc(&self, name: MetricName, desc: impl Into<String>, dur: Duration) {
        self.push(name, Some(desc.into()), dur);
    }

    fn push(&self, name: MetricName, desc: Option<String>, dur: Duration) {
        self.inner.lock().push(Entry { name, desc, dur });
    }

    pub(crate) fn drain(&self) -> Vec<Entry> {
        std::mem::take(&mut *self.inner.lock())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_appends_an_entry_without_a_description() {
        let t = Timings::default();
        t.record(MetricName::new("db"), Duration::from_millis(7));

        let entries = t.drain();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name.as_str(), "db");
        assert!(entries[0].desc.is_none());
        assert_eq!(entries[0].dur, Duration::from_millis(7));
    }

    #[test]
    fn record_with_desc_preserves_the_label() {
        let t = Timings::default();
        t.record_with_desc(MetricName::new("cache"), "warm", Duration::from_micros(50));

        let entries = t.drain();
        assert_eq!(entries[0].desc.as_deref(), Some("warm"));
    }

    #[test]
    fn drain_returns_in_recording_order_and_resets_state() {
        let t = Timings::default();
        t.record(MetricName::new("a"), Duration::from_millis(1));
        t.record(MetricName::new("b"), Duration::from_millis(2));
        t.record(MetricName::new("c"), Duration::from_millis(3));

        let first = t.drain();
        assert_eq!(
            first.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"],
        );
        assert!(t.drain().is_empty(), "drain must reset");
    }

    #[test]
    fn clone_shares_the_underlying_accumulator() {
        let a = Timings::default();
        let b = a.clone();
        a.record(MetricName::new("from-a"), Duration::from_millis(1));
        b.record(MetricName::new("from-b"), Duration::from_millis(2));

        let entries = a.drain();
        assert_eq!(entries.len(), 2);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"from-a"));
        assert!(names.contains(&"from-b"));
    }
}
