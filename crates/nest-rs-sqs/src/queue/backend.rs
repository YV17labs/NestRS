//! What the binding declares to the port: the capabilities it honours.

use nest_rs_queue::{Capabilities, Capability, QueueBackend};

/// The SQS backend: a delay is `DelaySeconds`, refiled past its fifteen
/// minutes. A unique key, a cancel, a throttle and a checkpoint have no home
/// on a standard queue and are not declared: the port refuses each at boot or
/// at the push.
pub(crate) static BACKEND: QueueBackend =
    QueueBackend::new("sqs", Capabilities::NONE.with(Capability::DelayedPush));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_declares_what_it_keeps_and_nothing_else() {
        let declared: Vec<Capability> = BACKEND.capabilities().iter().collect();
        assert_eq!(declared, [Capability::DelayedPush]);
    }
}
