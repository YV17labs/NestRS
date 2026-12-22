//! Covers `src/unit_spans.rs` as `init` installs it: every unit's span reaches
//! the trace export whatever the console writes, and a span the console's
//! filter closes stays out of it.

use nest_rs_authn::{AuthError, AuthnGuard, PrincipalIdentity, Strategy};
use nest_rs_core::__private::field;
use nest_rs_core::{AmbientValue, Correlation, async_trait, injectable, module};
use nest_rs_http::{HttpModule, Request, controller, routes};
use nest_rs_testing::TestApp;
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::common::v1::KeyValue;
use opentelemetry_proto::tonic::common::v1::any_value::Value;
use opentelemetry_proto::tonic::trace::v1::Span;
use opentelemetry_proto::tonic::trace::v1::status::StatusCode;
use prost::Message as _;

use crate::otlp::{Collector, Received, trace_exports, trusting};

/// Open the probe's unit under a console filtered to `warn`, with an `info`
/// span inside it, and return what the collector read of the traces.
fn under_warn(metrics: &str) -> Vec<Received> {
    let collector = Collector::serving();
    let otel = trusting(
        &collector,
        &[
            ("RUST_LOG", "warn"),
            ("OTEL_METRICS_EXPORTER", metrics),
            ("OTEL_LOGS_EXPORTER", "none"),
        ],
    );

    let unit = nestrs_unit_probe::open(&Correlation::minted(None));
    unit.in_scope(|| {
        drop(tracing::info_span!("probe.inside").entered());
        drop(
            tracing::info_span!(
                target: "probe_library",
                "probe.lookalike",
                parent_span_id = "a library's own field",
            )
            .entered(),
        );
    });
    drop(unit);
    drop(otel);

    trace_exports(&collector)
}

#[test]
fn a_units_span_is_exported_with_the_console_filtered_to_warn() {
    let exports = under_warn("none");

    assert!(
        exports
            .iter()
            .any(|export| export.holds(nestrs_unit_probe::WORK.name())),
        "the unit's span reached the collector: {exports:?}",
    );
}

#[test]
fn a_units_span_is_exported_with_the_console_filtered_to_warn_where_durations_count() {
    let exports = under_warn("otlp");

    assert!(
        exports
            .iter()
            .any(|export| export.holds(nestrs_unit_probe::WORK.name())),
        "the unit's span reached the collector: {exports:?}",
    );
}

#[test]
fn a_span_the_console_filter_closes_stays_out_of_the_trace_export() {
    let exports = under_warn("none");

    assert!(
        !exports.iter().any(|export| export.holds("probe.inside")),
        "the `info` span stayed out: {exports:?}",
    );
}

/// A library's span declaring a field named as a unit's is no unit: the
/// console's filter, and its clamps, decide it.
#[test]
fn a_span_shaped_like_a_units_outside_operation_span_stays_out_of_the_trace_export() {
    let exports = under_warn("none");

    assert!(
        !exports.iter().any(|export| export.holds("probe.lookalike")),
        "the lookalike stayed out: {exports:?}",
    );
}

/// A unit's span starts as it opens, the sampler's verdict read off it; the name
/// its edge learns later — a request's route — still names the exported span.
#[test]
fn a_name_recorded_after_the_unit_opened_names_its_exported_span() {
    let collector = Collector::serving();
    let otel = trusting(
        &collector,
        &[
            ("OTEL_METRICS_EXPORTER", "none"),
            ("OTEL_LOGS_EXPORTER", "none"),
        ],
    );

    let unit = nestrs_unit_probe::open(&Correlation::minted(None));
    nest_rs_core::operation_log::record_name(&unit, format_args!("GET /probe/{{id}}"));
    drop(unit);
    drop(otel);

    let exports = trace_exports(&collector);
    assert!(
        exports.iter().any(|export| export.holds("GET /probe/{id}")),
        "the span was renamed: {exports:?}",
    );
}

/// The words a failure line inside the probe's unit carries in `error`, which
/// nothing else the export holds says.
const FAILED_BECAUSE: &str = "the ledger at the eu-west warehouse refused";

/// The words an `info` line inside the probe's unit carries, below the filter.
const NOTED_BECAUSE: &str = "the ledger answered from its replica";

/// Open the probe's unit under a console filtered to `warn`, traces exported
/// alone, with an `error` line and an `info` line filed inside it — no cause
/// recorded on the span — and return what the collector read of the traces.
fn lines_under_warn() -> Vec<Received> {
    let collector = Collector::serving();
    let otel = trusting(
        &collector,
        &[
            ("RUST_LOG", "warn"),
            ("OTEL_METRICS_EXPORTER", "none"),
            ("OTEL_LOGS_EXPORTER", "none"),
        ],
    );

    let unit = nestrs_unit_probe::open(&Correlation::minted(None));
    unit.in_scope(|| {
        tracing::error!(target: "probe", error = FAILED_BECAUSE, "probe work failed");
        tracing::info!(target: "probe", error = NOTED_BECAUSE, "probe work noted");
    });
    drop(unit);
    drop(otel);

    trace_exports(&collector)
}

/// A line the console's filter admits, filed inside a unit's span, leaves with
/// it as one of its events, fields included: its words reach the trace
/// backend with logs exported nowhere.
#[test]
fn a_line_filed_in_a_units_span_leaves_with_it_as_an_event_under_traces_alone() {
    let exports = lines_under_warn();

    assert!(
        exports
            .iter()
            .any(|export| export.holds("probe work failed") && export.holds(FAILED_BECAUSE)),
        "the line and its `error` reached the collector: {exports:?}",
    );
}

/// A line the console's filter closes leaves no event on the span it was filed
/// in.
#[test]
fn a_line_the_console_filter_closes_leaves_no_event_on_its_units_span() {
    let exports = lines_under_warn();

    assert!(
        exports
            .iter()
            .any(|export| export.holds("probe work failed")),
        "the span and its admitted line reached the collector: {exports:?}",
    );
    assert!(
        !exports
            .iter()
            .any(|export| export.holds("probe work noted") || export.holds(NOTED_BECAUSE)),
        "the `info` line stayed out: {exports:?}",
    );
}

/// The probe's unit as the collector decoded it: traces exported alone under
/// a console filtered to `warn`, `vars` over that, `file` run inside the unit.
pub(crate) fn probe_unit_filing(vars: &[(&str, &str)], file: impl FnOnce()) -> Span {
    let collector = Collector::serving();
    let mut set = vec![
        ("RUST_LOG", "warn"),
        ("OTEL_METRICS_EXPORTER", "none"),
        ("OTEL_LOGS_EXPORTER", "none"),
    ];
    set.extend_from_slice(vars);
    let otel = trusting(&collector, &set);

    let unit = nestrs_unit_probe::open(&Correlation::minted(None));
    unit.in_scope(file);
    drop(unit);
    drop(otel);

    let exports = trace_exports(&collector);
    exports
        .iter()
        .flat_map(|export| {
            ExportTraceServiceRequest::decode(export.body.as_slice())
                .expect("an OTLP/protobuf trace export")
                .resource_spans
        })
        .flat_map(|resource| resource.scope_spans)
        .flat_map(|scope| scope.spans)
        .find(|span| span.name == nestrs_unit_probe::WORK.name())
        .unwrap_or_else(|| panic!("the unit's span was exported: {exports:?}"))
}

/// The string `attributes` hold under `key`.
pub(crate) fn string_under<'a>(attributes: &'a [KeyValue], key: &str) -> Option<&'a str> {
    let held = attributes.iter().find(|attribute| attribute.key == key)?;
    match held.value.as_ref()?.value.as_ref()? {
        Value::StringValue(said) => Some(said),
        _ => None,
    }
}

/// Whether `attributes` hold `key`, whatever its value.
fn holds_key(attributes: &[KeyValue], key: &str) -> bool {
    attributes.iter().any(|attribute| attribute.key == key)
}

/// The words a line carries in `error` with no message, or as an error value,
/// which nothing else the export holds says.
const REFUSED_BECAUSE: &str = "the ledger at the ap-south warehouse refused";

/// tracing-opentelemetry sets the status as the line is filed, before the SDK
/// applies the span's event limit: the span exports `Error` and counts the
/// line it dropped.
#[test]
fn a_span_whose_event_limit_dropped_its_error_line_still_exports_error() {
    let span = probe_unit_filing(&[("OTEL_SPAN_EVENT_COUNT_LIMIT", "0")], || {
        tracing::error!(target: "probe", error = FAILED_BECAUSE, "probe work failed");
    });

    let status = span.status.as_ref().expect("a status");
    assert_eq!(status.code(), StatusCode::Error, "{span:?}");
    assert_eq!(status.message, "", "{span:?}");
    assert!(span.events.is_empty(), "{:?}", span.events);
    assert_eq!(span.dropped_events_count, 1);
}

/// The description a line with no message and an `error` field gives its span
/// is written as the line is filed too, so it stands where the limit dropped
/// the line.
#[test]
fn a_span_whose_event_limit_dropped_its_error_field_line_is_still_described_by_it() {
    let span = probe_unit_filing(&[("OTEL_SPAN_EVENT_COUNT_LIMIT", "0")], || {
        tracing::warn!(target: "probe", error = %REFUSED_BECAUSE);
    });

    let status = span.status.as_ref().expect("a status");
    assert_eq!(status.code(), StatusCode::Error, "{span:?}");
    assert_eq!(status.message, REFUSED_BECAUSE);
    assert!(span.events.is_empty(), "{:?}", span.events);
    assert_eq!(span.dropped_events_count, 1);
}

/// So are the `exception.*` attributes a field holding an error value writes
/// on its span.
#[test]
fn a_span_whose_event_limit_dropped_its_error_value_line_still_holds_its_exception_attributes() {
    let failed = std::io::Error::other(REFUSED_BECAUSE);
    let span = probe_unit_filing(&[("OTEL_SPAN_EVENT_COUNT_LIMIT", "0")], || {
        tracing::warn!(
            target: "probe",
            error = &failed as &(dyn std::error::Error + 'static),
            "probe write failed",
        );
    });

    assert_eq!(
        string_under(&span.attributes, "exception.message"),
        Some(REFUSED_BECAUSE)
    );
    assert!(
        holds_key(&span.attributes, "exception.stacktrace"),
        "{span:?}"
    );
    assert!(span.events.is_empty(), "{:?}", span.events);
    assert_eq!(span.dropped_events_count, 1);
}

/// `init` keeps tracing-opentelemetry's mapping of a line with no message and
/// an `error` field: its span is `Error`, described by the value, and the line
/// leaves as an `exception` event, the value under `exception.message` alone.
#[test]
fn a_line_with_no_message_and_an_error_field_describes_its_span_and_leaves_as_an_exception_event() {
    let span = probe_unit_filing(&[], || {
        tracing::warn!(target: "probe", error = %REFUSED_BECAUSE);
    });

    let status = span.status.as_ref().expect("a status");
    assert_eq!(status.code(), StatusCode::Error, "{span:?}");
    assert_eq!(status.message, REFUSED_BECAUSE);
    let event = span
        .events
        .iter()
        .find(|event| event.name == "exception")
        .unwrap_or_else(|| panic!("an `exception` event: {:?}", span.events));
    assert_eq!(
        string_under(&event.attributes, "exception.message"),
        Some(REFUSED_BECAUSE)
    );
    assert!(!holds_key(&event.attributes, "error"), "{event:?}");
}

/// `init` keeps its mapping of a field holding an error value too: no status
/// of its own, and `exception.message` and `exception.stacktrace` on the span
/// and on the event, which keeps the field and its chain.
#[test]
fn a_field_holding_an_error_value_leaves_exception_attributes_on_its_event_and_its_span() {
    let failed = std::io::Error::other(REFUSED_BECAUSE);
    let span = probe_unit_filing(&[], || {
        tracing::warn!(
            target: "probe",
            error = &failed as &(dyn std::error::Error + 'static),
            "probe write failed",
        );
    });

    assert!(
        span.status
            .as_ref()
            .is_none_or(|status| status.code() == StatusCode::Unset),
        "{span:?}"
    );
    assert_eq!(
        string_under(&span.attributes, "exception.message"),
        Some(REFUSED_BECAUSE)
    );
    assert!(
        holds_key(&span.attributes, "exception.stacktrace"),
        "{span:?}"
    );
    let event = span
        .events
        .iter()
        .find(|event| event.name == "probe write failed")
        .unwrap_or_else(|| panic!("the line's event: {:?}", span.events));
    assert_eq!(
        string_under(&event.attributes, "exception.message"),
        Some(REFUSED_BECAUSE)
    );
    assert_eq!(
        string_under(&event.attributes, "error"),
        Some(REFUSED_BECAUSE)
    );
    for key in ["exception.stacktrace", "error.chain"] {
        assert!(holds_key(&event.attributes, key), "{key}: {event:?}");
    }
}

/// The marks add up: a line at `error` holding an error value fails its span
/// with no description, as its level does alone, and leaves the exception
/// attributes its field does alone.
#[test]
fn a_line_at_error_holding_an_error_value_fails_its_span_and_leaves_its_exception_attributes() {
    let failed = std::io::Error::other(REFUSED_BECAUSE);
    let span = probe_unit_filing(&[], || {
        tracing::error!(
            target: "probe",
            error = &failed as &(dyn std::error::Error + 'static),
            "probe write failed",
        );
    });

    let status = span.status.as_ref().expect("a status");
    assert_eq!(status.code(), StatusCode::Error, "{span:?}");
    assert_eq!(status.message, "", "{span:?}");
    assert_eq!(
        string_under(&span.attributes, "exception.message"),
        Some(REFUSED_BECAUSE)
    );
    assert!(
        holds_key(&span.attributes, "exception.stacktrace"),
        "{span:?}"
    );
    let event = span
        .events
        .iter()
        .find(|event| event.name == "probe write failed")
        .unwrap_or_else(|| panic!("the line's event: {:?}", span.events));
    assert_eq!(
        string_under(&event.attributes, "error"),
        Some(REFUSED_BECAUSE)
    );
    assert!(holds_key(&event.attributes, "error.chain"), "{event:?}");
}

/// An error value is no `error` field formatted as text: filed under that
/// name with no message, it sets no status and its event is not named
/// `exception`.
#[test]
fn a_line_with_no_message_whose_error_field_holds_an_error_value_sets_no_status() {
    let failed = std::io::Error::other(REFUSED_BECAUSE);
    let cause: &(dyn std::error::Error + 'static) = &failed;
    let span = probe_unit_filing(&[], || {
        tracing::warn!(target: "probe", error = cause);
    });

    assert!(
        span.status
            .as_ref()
            .is_none_or(|status| status.code() == StatusCode::Unset),
        "{span:?}"
    );
    assert_eq!(
        string_under(&span.attributes, "exception.message"),
        Some(REFUSED_BECAUSE)
    );
    let [event] = span.events.as_slice() else {
        panic!("one event: {:?}", span.events)
    };
    assert_ne!(event.name, "exception", "{event:?}");
    assert_eq!(
        string_under(&event.attributes, "error"),
        Some(REFUSED_BECAUSE)
    );
    assert_eq!(
        string_under(&event.attributes, "exception.message"),
        Some(REFUSED_BECAUSE)
    );
}

/// A line matching every row takes each one's mark: its `error` field
/// describes the span its level failed and names the event `exception`, and
/// its error value leaves its own attributes beside, `exception.message` a
/// second time on the event.
#[test]
fn a_line_at_error_with_no_message_an_error_field_and_an_error_value_takes_every_mark() {
    let failed = std::io::Error::other(FAILED_BECAUSE);
    let source: &(dyn std::error::Error + 'static) = &failed;
    let span = probe_unit_filing(&[], || {
        tracing::error!(target: "probe", error = %REFUSED_BECAUSE, cause = source);
    });

    let status = span.status.as_ref().expect("a status");
    assert_eq!(status.code(), StatusCode::Error, "{span:?}");
    assert_eq!(status.message, REFUSED_BECAUSE);
    assert_eq!(
        string_under(&span.attributes, "exception.message"),
        Some(FAILED_BECAUSE)
    );
    assert!(
        holds_key(&span.attributes, "exception.stacktrace"),
        "{span:?}"
    );
    let [event] = span.events.as_slice() else {
        panic!("one event: {:?}", span.events)
    };
    assert_eq!(event.name, "exception", "{event:?}");
    assert_eq!(
        string_under(&event.attributes, "cause"),
        Some(FAILED_BECAUSE)
    );
    assert!(holds_key(&event.attributes, "cause.chain"), "{event:?}");
    assert!(!holds_key(&event.attributes, "error"), "{event:?}");
    let said: Vec<&str> = event
        .attributes
        .iter()
        .filter(|attribute| attribute.key == "exception.message")
        .filter_map(
            |attribute| match attribute.value.as_ref()?.value.as_ref()? {
                Value::StringValue(said) => Some(said.as_str()),
                _ => None,
            },
        )
        .collect();
    assert_eq!(said, [REFUSED_BECAUSE, FAILED_BECAUSE], "{event:?}");
}

/// Fails the day tracing-opentelemetry keeps `log.` for the records of the
/// `log` crate alone: it exports no field of a line named under it, whatever
/// the value's kind, an error value aside.
#[test]
fn upstream_tracing_opentelemetry_still_exports_no_field_named_under_log() {
    let failed = std::io::Error::other(REFUSED_BECAUSE);
    let span = probe_unit_filing(&[], || {
        tracing::warn!(
            target: "probe",
            shard = "eu-west",
            log.record.uid = "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            log.attempt = 3_i64,
            log.share = 0.5_f64,
            log.retried = true,
            log.rows = 3_u64,
            log.cause = &failed as &(dyn std::error::Error + 'static),
            "probe read",
        );
    });

    let event = span
        .events
        .iter()
        .find(|event| event.name == "probe read")
        .unwrap_or_else(|| panic!("the line's event: {:?}", span.events));
    assert_eq!(string_under(&event.attributes, "shard"), Some("eu-west"));
    let mut under_log: Vec<&str> = event
        .attributes
        .iter()
        .map(|attribute| attribute.key.as_str())
        .filter(|key| key.starts_with("log."))
        .collect();
    under_log.sort_unstable();
    assert_eq!(
        under_log,
        ["log.cause", "log.cause.chain"],
        "tracing-opentelemetry now exports a field named under `log.`: drop the `log.` \
         paragraph of docs/src/content/docs/opentelemetry/index.mdx (Tracing your own code) \
         and its clause in the paragraph before, and close \
         .claude/upstream/tracing-opentelemetry.md's entry",
    );
}

/// An app's `info` span, and a library's, under a console filter that quiets
/// everything to `warn` but names the app's target, as the `/opentelemetry/`
/// page says to write it, returned with what the collector read of the traces.
fn spans_under_warn_naming_the_app() -> Vec<Received> {
    let collector = Collector::serving();
    let otel = trusting(
        &collector,
        &[
            ("RUST_LOG", "warn,features=info"),
            ("OTEL_METRICS_EXPORTER", "none"),
            ("OTEL_LOGS_EXPORTER", "none"),
        ],
    );

    drop(tracing::info_span!(target: "features::users", "users.lookup").entered());
    drop(tracing::info_span!(target: "probe_library", "library.lookup").entered());
    drop(otel);

    trace_exports(&collector)
}

/// `RUST_LOG=warn,features=info` keeps the console quiet and the app's own
/// spans exported, and opens nothing else.
#[test]
fn an_apps_span_its_target_names_is_exported_under_a_console_quieted_to_warn() {
    let exports = spans_under_warn_naming_the_app();

    assert!(
        exports.iter().any(|export| export.holds("users.lookup")),
        "the app's span reached the collector: {exports:?}",
    );
    assert!(
        !exports.iter().any(|export| export.holds("library.lookup")),
        "a target the filter does not name stayed out: {exports:?}",
    );
}

/// The identity [`Signing`] authenticates every request as.
const ACTOR: &str = "user-5f2e9c";

/// A principal naming [`ACTOR`].
#[derive(Clone)]
struct Signed;

impl AmbientValue for Signed {}

impl PrincipalIdentity for Signed {
    fn actor_id(&self) -> Option<String> {
        Some(ACTOR.to_owned())
    }
}

/// A strategy admitting every request as [`ACTOR`].
#[injectable]
#[derive(Default)]
struct Signing;

#[async_trait]
impl Strategy for Signing {
    type Principal = Signed;

    async fn authenticate(&self, _req: &mut Request) -> Result<Self::Principal, AuthError> {
        Ok(Signed)
    }
}

type SignedAuthn = AuthnGuard<Signing>;

#[controller(path = "/signed")]
#[use_guards(SignedAuthn)]
struct SignedController;

#[routes]
impl SignedController {
    #[get("/")]
    async fn read(&self) -> &'static str {
        "read"
    }
}

#[module(imports = [HttpModule], providers = [Signing, SignedAuthn, SignedController])]
struct SignedModule;

/// An authenticated request's exported span names its actor under the
/// conventions' key, and no span exports the key its lines carry.
#[test]
fn an_authenticated_request_s_span_names_its_actor_under_enduser_id() {
    let collector = Collector::serving();
    let otel = trusting(
        &collector,
        &[
            ("OTEL_METRICS_EXPORTER", "none"),
            ("OTEL_LOGS_EXPORTER", "none"),
        ],
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let app = TestApp::for_module::<SignedModule>()
            .await
            .expect("the guarded route boots");
        app.http().get("/signed").send().await.assert_status_is_ok();
    });
    drop(runtime);
    drop(otel);

    let exports = trace_exports(&collector);
    let named: Vec<&Received> = exports
        .iter()
        .filter(|export| export.holds(ACTOR))
        .collect();
    assert!(
        !named.is_empty(),
        "the request's span names its actor: {exports:?}"
    );
    assert!(
        named.iter().all(|export| export.holds(field::ENDUSER_ID)),
        "under the conventions' key: {exports:?}",
    );
    assert!(
        !exports.iter().any(|export| export.holds(field::ACTOR_ID)),
        "no span exports the lines' key: {exports:?}",
    );
}
