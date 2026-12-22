//! Covers `src/said_errors.rs` as `init` installs it: an error value leaves in
//! both exports as `error_message` says it, and nothing a claimed type displays
//! for itself leaves in either.

use nest_rs_core::SafeLink;
use opentelemetry_proto::tonic::common::v1::KeyValue;
use opentelemetry_proto::tonic::common::v1::any_value::Value;

use crate::otlp::{Collector, LOGS_ALONE, log_exports, record_of, trusting};
use crate::unit_spans::{probe_unit_filing, string_under};

/// What the driver's own sentence quotes, which no export may hold.
const QUOTED: &str = "ada@example.com";

/// What the driver says in its place.
const SAID: &str = "unique violation 23505";

/// The whole chain, as the console's line says it.
const SENTENCE: &str = "the import failed: unique violation 23505";

#[derive(Debug, thiserror::Error)]
#[error("duplicate key: ({quoted}) already exists")]
struct Refused {
    quoted: &'static str,
}

fn say(link: &(dyn std::error::Error + 'static)) -> Option<String> {
    link.is::<Refused>().then(|| SAID.to_owned())
}

nest_rs_core::inventory::submit! { SafeLink::new(say) }

#[derive(Debug, thiserror::Error)]
#[error("the import failed")]
struct ImportFailed(#[source] Refused);

/// File the line both tests read, whose `error` holds the failure as a value.
fn file_the_failure() {
    let failed = ImportFailed(Refused { quoted: QUOTED });
    tracing::warn!(
        target: "probe",
        error = &failed as &(dyn std::error::Error + 'static),
        "probe import failed",
    );
}

/// The strings `attributes` hold as an array under `key`.
fn strings_under<'a>(attributes: &'a [KeyValue], key: &str) -> Option<Vec<&'a str>> {
    let held = attributes.iter().find(|attribute| attribute.key == key)?;
    let Value::ArrayValue(array) = held.value.as_ref()?.value.as_ref()? else {
        return None;
    };
    array
        .values
        .iter()
        .map(|value| match value.value.as_ref()? {
            Value::StringValue(said) => Some(said.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn an_error_value_leaves_in_the_trace_export_as_its_line_says_it() {
    let span = probe_unit_filing(&[], file_the_failure);

    let event = span
        .events
        .iter()
        .find(|event| event.name == "probe import failed")
        .unwrap_or_else(|| panic!("the line's event: {:?}", span.events));
    for attributes in [&span.attributes, &event.attributes] {
        assert_eq!(
            string_under(attributes, "exception.message"),
            Some(SENTENCE)
        );
        assert_eq!(
            strings_under(attributes, "exception.stacktrace"),
            Some(vec![SAID])
        );
    }
    assert_eq!(string_under(&event.attributes, "error"), Some(SENTENCE));
    assert_eq!(
        strings_under(&event.attributes, "error.chain"),
        Some(vec![SAID])
    );
    assert!(!format!("{span:?}").contains(QUOTED), "{span:?}");
}

#[test]
fn an_error_value_leaves_in_the_log_export_as_its_line_says_it() {
    let collector = Collector::serving();
    let otel = trusting(&collector, &LOGS_ALONE);
    file_the_failure();
    // The bridge writes an error's own `Display` and none of its sources': the
    // driver's sentence is exported where its error is the value.
    tracing::warn!(
        target: "probe",
        error = &Refused { quoted: QUOTED } as &(dyn std::error::Error + 'static),
        "probe row refused",
    );
    drop(otel);

    let record = record_of(&collector, "probe import failed");
    assert_eq!(
        string_under(&record.attributes, "exception.message"),
        Some(SENTENCE)
    );
    assert_eq!(
        string_under(
            &record_of(&collector, "probe row refused").attributes,
            "exception.message"
        ),
        Some(SAID)
    );
    assert!(
        !log_exports(&collector)
            .iter()
            .any(|export| export.holds(QUOTED)),
        "{record:?}"
    );
    assert_eq!(
        string_under(&record.attributes, "error"),
        None,
        "opentelemetry-appender-tracing now names the field an error value was recorded in, \
         beside `exception.message`: {record:?}"
    );
}
