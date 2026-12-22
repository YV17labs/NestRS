//! The records of the `log` crate, exported under the target each names, which
//! the bridge leaves in a field
//! (`.claude/upstream/opentelemetry-appender-tracing.md`).

use std::time::Duration;

use nest_rs_core::__private::{BRIDGED_TARGET, is_bridged};
use opentelemetry::InstrumentationScope;
use opentelemetry::logs::{AnyValue, LogRecord as _};
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::logs::{LogProcessor, SdkLogRecord};

/// Names a record filed through the `log` crate by its own target, as the
/// console's line does; laid ahead of the batch processor, which exports the
/// record as this hands it on.
#[derive(Debug)]
pub(crate) struct BridgedRecords;

impl LogProcessor for BridgedRecords {
    fn emit(&self, record: &mut SdkLogRecord, _: &InstrumentationScope) {
        let target = record.target().map_or("", |target| &**target);
        if !is_bridged(target, record.event_name().unwrap_or_default()) {
            return;
        }
        let named = record
            .attributes_iter()
            .find_map(|(key, value)| match value {
                AnyValue::String(target) if key.as_str() == BRIDGED_TARGET => {
                    Some(target.as_str().to_owned())
                }
                _ => None,
            });
        if let Some(target) = named {
            record.set_target(target);
        }
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    /// Holds nothing to release: the SDK's default would say otherwise at `warn`.
    fn shutdown_with_timeout(&self, _: Duration) -> OTelSdkResult {
        Ok(())
    }
}
