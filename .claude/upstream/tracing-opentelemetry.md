# tracing-opentelemetry

## A span's name recorded after it started is dropped

- **Seen** — 0.34.0: `on_record` updates a started span through
  `SpanBuilderUpdates::update_span` (`src/layer.rs:242`), which applies the
  status and the attributes and drops `otel.name`; a span starts as soon as its
  context is read (`OpenTelemetrySpanExt::context`).
- **Effect** — the framework reads the sampler's verdict off every unit's span as
  it opens, which starts it, so every HTTP request, named once the router
  matched, exported as `http.request`.
- **Our side** — `operation_log::record_name` records `otel.name` and calls the
  rename the linker seeds, `SpanRef::update_name`
  (`crates/nest-rs-opentelemetry/src/linker.rs`).
- **Canary** — `nest-rs-opentelemetry`'s integration
  `linker::upstream_tracing_opentelemetry_still_drops_a_name_recorded_on_a_started_span`.
- **Upstream** — not filed.
- **When fixed** — remove `rename` and its seed from `linker.rs`;
  `record_name` stays the edges' one call. Minutes.
- **Ticket** —

  > **`otel.name` recorded on a started span is ignored**
  >
  > Once a span's OpenTelemetry context exists (after `context()`, or on enter
  > with context activation), `on_record` applies `SpanBuilderUpdates` through
  > `update_span`, which sets the status and the attributes but drops `name`
  > (and `span_kind`, which the API cannot change). A span named late — an HTTP
  > server span named `{method} {route}` once the router matched — keeps its
  > static name. `SpanRef::update_name` exists for this; could `update_span`
  > call it when `otel.name` is recorded?

## An `error` event fails the span it is filed in, whatever that span's unit answered

- **Seen** — 0.34.0: `OpenTelemetryLayer::on_event` sets the status of the span
  an event is filed in to `Error("")` when the event's level is `ERROR` — in the
  `OtelDataState::Builder` arm while the status is unset, in the `Context` arm
  on every such event (`src/layer.rs`, around lines 1446 and 1463). No setting
  turns it off: `with_error_events_to_status` governs only an unnamed event's
  `error` field.
- **Effect** — a span that takes an `error` line, the app's or the
  framework's, as one of its events, kept or dropped by its event limit,
  exports `Error` whatever its unit answered.
- **Our side** — none: a documented limit, in
  `.claude/decisions/client-error-is-its-line.md` (2026-11-14, *The limits*) and
  `docs/src/content/docs/opentelemetry/index.mdx` (*A failed span says why*).
  Keeping the framework's `error` lines off the trace layer would drop every
  span event it writes, which is no fix of this.
- **Canary** — `nest-rs-opentelemetry`'s unit test
  `linker::tests::upstream_tracing_opentelemetry_still_fails_the_span_an_error_event_is_filed_in`.
- **Upstream** — not filed.
- **When fixed** — a setting turning it off: `init` sets it, and the limit
  leaves the decision and the page. An hour.
- **Ticket** —

  > **An `ERROR` event sets its span's status with no way to turn it off**
  >
  > `on_event` sets the status of the span an event is filed in to
  > `Status::error("")` whenever the event's level is `ERROR`, in both the
  > builder and the started arm. An instrumented service that logs a failure
  > it then recovers from — a fallback answered `200`, an error a handler logs
  > and handles — exports its span as failed, against the semantic conventions'
  > *Recording errors*, which leave the status to the operation's outcome.
  > `with_error_events_to_status(false)` covers only an unnamed event's `error`
  > field. Could the level mapping follow that setting, or one of its own?

## A field named under `log.` leaves on no span event

- **Seen** — 0.34.0, with its default feature `tracing-log`: the span-event
  visitor, `SpanEventVisitor`, drops a field whose name starts with `log.` in
  `record_bool`, `record_f64`, `record_i64`, `record_str` and `record_debug`
  (`src/layer.rs`, around lines 270, 287, 304, 342 and 381), so a `u64` too,
  which reaches `record_debug`; `record_error` keeps it. The prefix is meant
  for the metadata `tracing-log` gives a record of the `log` crate, but the
  match reads the field's name alone, whatever filed the line.
- **Effect** — a field of the app's named under `log.` (`log.attempt = 3`) is
  on the console's line and on no span event, unless it holds an error value.
- **Our side** — none: a documented limit, in
  `docs/src/content/docs/opentelemetry/index.mdx` (*Tracing your own code*).
- **Canary** — `nest-rs-opentelemetry`'s integration
  `unit_spans::upstream_tracing_opentelemetry_still_exports_no_field_named_under_log`.
- **Upstream** — not filed.
- **When fixed** — the page's paragraph on `log.` and its clause in the one
  before it leave. Minutes.
- **Ticket** —

  > **A `tracing` field named `log.*` is dropped from span events**
  >
  > With `tracing-log` on (a default feature), `SpanEventVisitor` skips every
  > field whose name starts with `log.` in `record_bool`, `record_f64`,
  > `record_i64`, `record_str` and `record_debug`, to leave out the metadata
  > `tracing-log` attaches to a `log` record. The match reads only the name,
  > so a native `tracing` event's own field, `tracing::warn!(log.attempt = 3,
  > "retried")`, never reaches the span event, while `record_error` keeps
  > such a field. Could the skip apply only to an event `tracing-log`
  > normalized (`NormalizeEvent::normalized_metadata` returning `Some`)?

## An unsigned integer is read as text

- **Seen** — 0.34.0: the span-event visitor, `SpanEventVisitor`, implements
  `record_bool`, `record_f64`, `record_i64`, `record_str`, `record_debug` and
  `record_error` (`src/layer.rs`, around lines 262-461), and no `record_u64`;
  tracing-core 0.1.36's default `record_u64` calls `record_debug`
  (`src/field.rs`, around line 296), as do `record_u128`, `record_i128` and
  `record_bytes`. `record_debug`'s `error` arm takes such a value on an event
  with no message.
- **Effect** — `tracing::warn!(error = 503_u16)` sets its span's status to
  `Error("503")` and names its event `exception`, where `error = 503_i32` is an
  attribute and sets no status; any other field holding an unsigned integer
  leaves the event as a string.
- **Our side** — none: a documented limit, in
  `docs/src/content/docs/opentelemetry/index.mdx` (*A failed span says why*,
  the second row of tracing-opentelemetry's table).
- **Canary** — `nest-rs-opentelemetry`'s unit test
  `linker::tests::upstream_tracing_opentelemetry_still_reads_an_unsigned_error_field_as_text`.
- **Upstream** — not filed.
- **When fixed** — the unsigned integer moves to the row's list of kinds left
  alone. Minutes.
- **Ticket** —

  > **`SpanEventVisitor` has no `record_u64`, so an unsigned field is text**
  >
  > `SpanEventVisitor` implements `record_i64` but not `record_u64`, so
  > tracing-core's default sends an unsigned integer to `record_debug`: the
  > field leaves the span event as a string. An `error` field holding one, on
  > an event with no message, reaches the `error` arm, which sets the span's
  > status to `Error("503")` for `error = 503_u16`, while `error = 503_i32`
  > stays an attribute. `SpanAttributeVisitor` has the same gap. Could both
  > implement `record_u64`, recording the value as an `i64` where it fits?
