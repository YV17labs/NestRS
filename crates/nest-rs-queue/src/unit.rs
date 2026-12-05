//! The canonical names of the units of work this edge opens — declared by the
//! port, whose [`QueueWorker`](crate::QueueWorker) opens a job's on every
//! backend, and whose foreign-message handling a backend's listener runs.

use nest_rs_core::duration_histogram::{DurationHistogram, MetricAttribute, REQUEST_BOUNDARIES};
use nest_rs_core::operation_log::Unit;

/// One queue job attempt.
pub const JOB: Unit = nest_rs_core::unit!(
    "queue.job",
    target: crate::TARGET,
    kind: Consumer,
    duration: PROCESS_DURATION,
);

/// One foreign message — one no push sealed — handled by a backend's
/// listener.
pub const MESSAGE: Unit = nest_rs_core::unit!(
    "queue.message",
    target: crate::TARGET,
    kind: Consumer,
    duration: PROCESS_DURATION,
);

/// The messaging conventions' processing duration, keyed by the backend and
/// the queue a processor declares or a listener reads: a job's and a foreign
/// message's units share the one instrument, as the conventions name one
/// `process` histogram whatever the message.
const PROCESS_DURATION: DurationHistogram = DurationHistogram::new(
    "messaging.process.duration",
    "Duration of processing operation.",
    REQUEST_BOUNDARIES,
    &[
        MetricAttribute::bounded("messaging.system"),
        MetricAttribute::known("messaging.operation.name", &[crate::consume::PROCESS]),
        MetricAttribute::bounded("messaging.destination.name"),
    ],
);

#[cfg(test)]
mod tests {
    use nest_rs_core::Edge;

    use super::*;

    #[test]
    fn the_unit_names_its_edge() {
        assert_eq!(JOB.edge(), Some(Edge::Queue));
        assert_eq!(MESSAGE.edge(), Some(Edge::Queue));
    }

    #[test]
    fn a_foreign_message_records_the_process_duration_a_job_does() {
        assert_eq!(MESSAGE.duration(), Some(&PROCESS_DURATION));
        assert_eq!(MESSAGE.duration(), JOB.duration());
    }
}
