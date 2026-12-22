//! Covers `src/bridged_records.rs` as `init` installs it: a record filed
//! through the `log` crate leaves in the scope its own target names, as the
//! console's line does, and a `tracing` event's in its callsite's.

use nest_rs_core::__private::install_global_subscriber;
use opentelemetry::logs::AnyValue;
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_sdk::logs::{InMemoryLogExporter, SdkLoggerProvider};
use tracing_subscriber::Registry;
use tracing_subscriber::layer::SubscriberExt as _;

use crate::otlp::{Collector, LOGS_ALONE, scoped_record_of, trusting};

/// The body of the line each test files.
const LINE: &str = "connection reset";

/// The scope the record of the line `file` files left in.
fn scope_of(file: impl FnOnce()) -> String {
    let collector = Collector::serving();
    let otel = trusting(&collector, &LOGS_ALONE);
    file();
    drop(otel);
    scoped_record_of(&collector, LINE).0
}

#[test]
fn a_log_crates_record_is_exported_in_the_scope_its_target_names() {
    let scope = scope_of(|| log::warn!(target: "third_party::client", "{LINE}"));
    assert_eq!(scope, "third_party::client");
}

/// Whatever fields it holds, one named as `tracing-log` names a target included.
#[test]
fn a_tracing_events_record_keeps_its_callsites_scope() {
    let scope = scope_of(|| {
        tracing::warn!(
            target: "probe",
            attempt = 1_u64,
            log.target = "third_party::client",
            "{LINE}",
        );
    });
    assert_eq!(scope, "probe");
}

/// Fails the day opentelemetry-appender-tracing names a record of the `log`
/// crate by the target the record itself carries.
#[test]
fn upstream_opentelemetry_appender_tracing_still_names_a_log_crates_record_log() {
    let exporter = InMemoryLogExporter::default();
    let provider = SdkLoggerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    let bridge = OpenTelemetryTracingBridge::new(&provider);
    assert!(
        install_global_subscriber(Registry::default().with(bridge)),
        "the test's own process holds no other subscriber"
    );
    log::warn!(target: "third_party::client", "{LINE}");

    let exported = exporter.get_emitted_logs().expect("the records read");
    let record = exported
        .iter()
        .map(|exported| &exported.record)
        .find(
            |record| matches!(record.body(), Some(AnyValue::String(body)) if body.as_str() == LINE),
        )
        .unwrap_or_else(|| panic!("the line was exported: {exported:?}"));
    assert_eq!(
        record.target().map(|target| &**target),
        Some("log"),
        "opentelemetry-appender-tracing now names a record of the `log` crate itself: remove \
         src/bridged_records.rs and its line in src/otlp.rs, and close the entry in \
         .claude/upstream/opentelemetry-appender-tracing.md",
    );
}
