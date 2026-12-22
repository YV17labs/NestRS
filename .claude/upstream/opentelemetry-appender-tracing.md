# opentelemetry-appender-tracing

## A record of the `log` crate leaves with the target `log`

- **Seen** — 0.33.1: `OpenTelemetryTracingBridge::on_event` names a record by
  its event's static metadata, `log_record.set_target(metadata.target())`
  (`src/layer.rs`, around line 497). `tracing-log` files every record of the
  `log` crate under one callsite whose target is `log`, the record's own in the
  field `log.target`. The feature `experimental_metadata_attributes` reads the
  normalized metadata for its `code.*` attributes alone and leaves the target.
- **Effect** — a line a library files through `log` is exported in the scope
  `log`, where the console names the library.
- **Our side** — `BridgedRecords`
  (`crates/nest-rs-opentelemetry/src/bridged_records.rs`), a log processor ahead
  of the batch one, names the record by its `log.target`.
- **Canary** — `nest-rs-opentelemetry`'s integration
  `bridged_records::upstream_opentelemetry_appender_tracing_still_names_a_log_crates_record_log`.
- **Upstream** — not filed.
- **When fixed** — remove `bridged_records.rs` and its line in `otlp.rs`;
  `is_bridged` and `BRIDGED_TARGET` stay the console's and `LogCapture`'s.
  Minutes.
- **Ticket** —

  > **A `log` record bridged by `tracing-log` is exported with the target `log`**
  >
  > `on_event` sets the record's target from `event.metadata().target()`. For an
  > event `tracing-log` made of a `log` record that is the constant `log`, the
  > record's own target sitting in the field `log.target`, so every library
  > logging through `log` shares one instrumentation scope. With
  > `experimental_metadata_attributes` the layer already computes
  > `normalized_metadata()`, and uses it for the `code.*` attributes only. Could
  > `set_target` read the normalized target when there is one, whatever the
  > feature?

## An error value keeps its message alone, under no field name

- **Seen** — 0.33.1: `EventVisitor::record_error` ignores the field it is handed
  and adds one attribute, `exception.message`, the value's `Display`
  (`src/layer.rs`, around line 87).
- **Effect** — a log record holds no attribute under the field's name and no
  cause apart, where the trace export keeps both, and a line holding two error
  values leaves two `exception.message`.
- **Our side** — none: the first part is a documented limit, in
  `docs/src/content/docs/opentelemetry/index.mdx` (*Logs*). The message is the
  whole chain, said by `SaidErrors`
  (`crates/nest-rs-opentelemetry/src/said_errors.rs`), so no cause is lost.
- **Canary** — the assertion that the record holds no `error` attribute, in
  `nest-rs-opentelemetry`'s integration
  `said_errors::an_error_value_leaves_in_the_log_export_as_its_line_says_it`.
- **Upstream** — not filed.
- **When fixed** — the page's sentence on the field's name leaves. Minutes.
- **Ticket** —

  > **`record_error` drops the field's name and the error's sources**
  >
  > `EventVisitor::record_error` adds `exception.message` with the error's
  > `Display` and ignores `field`. An event recording two errors
  > (`warn!(read = &a as &dyn Error, write = &b as &dyn Error)`) exports two
  > attributes under one key and cannot say which is which, and the sources are
  > lost. `tracing-opentelemetry` keeps the field, its `.chain` and
  > `exception.stacktrace`. Could the bridge keep the field's name beside
  > `exception.message`, and the sources in `exception.stacktrace`?
