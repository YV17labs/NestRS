//! Error values handed to a layer as the console says them: a layer reads an
//! error value by its own `Display` and each of its sources', past every
//! `SafeLink`.

use std::any::TypeId;
use std::error::Error;
use std::fmt;

use tracing::field::{Field, FieldSet, Value, ValueSet, Visit, display};
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::Interest;
use tracing::{Dispatch, Event, Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use crate::error_message::{one_sentence, said_links};

/// `L`, handed each error value of an event or a span as a `SaidChain`, and
/// what holds none as it was filed.
pub struct SaidErrors<L>(pub L);

impl<S, L> Layer<S> for SaidErrors<L>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    L: Layer<S>,
{
    fn on_register_dispatch(&self, subscriber: &Dispatch) {
        self.0.on_register_dispatch(subscriber);
    }

    fn on_layer(&mut self, subscriber: &mut S) {
        self.0.on_layer(subscriber);
    }

    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        self.0.register_callsite(metadata)
    }

    fn enabled(&self, metadata: &Metadata<'_>, ctx: Context<'_, S>) -> bool {
        self.0.enabled(metadata, ctx)
    }

    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if !holds_an_error(|visitor| attrs.record(visitor)) {
            return self.0.on_new_span(attrs, id, ctx);
        }
        let metadata = attrs.metadata();
        said(
            metadata.fields(),
            |visitor| attrs.record(visitor),
            |values| {
                let attrs = match attrs.parent() {
                    Some(parent) => Attributes::child_of(parent.clone(), metadata, values),
                    None if attrs.is_root() => Attributes::new_root(metadata, values),
                    None => Attributes::new(metadata, values),
                };
                self.0.on_new_span(&attrs, id, ctx);
            },
        );
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        self.0.max_level_hint()
    }

    fn on_record(&self, span: &Id, values: &Record<'_>, ctx: Context<'_, S>) {
        if !holds_an_error(|visitor| values.record(visitor)) {
            return self.0.on_record(span, values, ctx);
        }
        // The inner layer reads the same registry: a span it does not hold is one
        // nothing could be recorded on.
        let Some(metadata) = ctx.metadata(span) else {
            return;
        };
        said(
            metadata.fields(),
            |visitor| values.record(visitor),
            |values| self.0.on_record(span, &Record::new(values), ctx),
        );
    }

    fn on_follows_from(&self, span: &Id, follows: &Id, ctx: Context<'_, S>) {
        self.0.on_follows_from(span, follows, ctx);
    }

    fn event_enabled(&self, event: &Event<'_>, ctx: Context<'_, S>) -> bool {
        self.0.event_enabled(event, ctx)
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        said_event(event, |event| self.0.on_event(event, ctx));
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        self.0.on_enter(id, ctx);
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        self.0.on_exit(id, ctx);
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        self.0.on_close(id, ctx);
    }

    fn on_id_change(&self, old: &Id, new: &Id, ctx: Context<'_, S>) {
        self.0.on_id_change(old, new, ctx);
    }

    #[expect(
        unsafe_code,
        reason = "the trait's one downcast is an unsafe fn, handed on unchanged"
    )]
    unsafe fn downcast_raw(&self, id: TypeId) -> Option<*const ()> {
        if id == TypeId::of::<Self>() {
            return Some(std::ptr::from_ref(self).cast());
        }
        // SAFETY: `L` answers for its own types, under the contract this method
        // was called with.
        unsafe { self.0.downcast_raw(id) }
    }
}

/// Hand `to` the event as it was filed when it holds no error value, and
/// otherwise the same event, its parent kept, each error value said.
pub(crate) fn said_event(event: &Event<'_>, to: impl FnOnce(&Event<'_>)) {
    if !holds_an_error(|visitor| event.record(visitor)) {
        return to(event);
    }
    let metadata = event.metadata();
    said(
        metadata.fields(),
        |visitor| event.record(visitor),
        |values| {
            let event = if event.is_contextual() {
                Event::new(metadata, values)
            } else {
                Event::new_child_of(event.parent().cloned(), metadata, values)
            };
            to(&event);
        },
    );
}

/// Whether what `record` visits holds an error value.
fn holds_an_error(record: impl FnOnce(&mut dyn Visit)) -> bool {
    let mut noted = Noted(false);
    record(&mut noted);
    noted.0
}

/// Hand `to` the values `record` visits, each error value said.
fn said(fields: &FieldSet, record: impl FnOnce(&mut dyn Visit), to: impl FnOnce(&ValueSet<'_>)) {
    let mut kept = Kept((0..fields.len()).map(|_| None).collect());
    record(&mut kept);
    let values: Vec<_> = kept.0.iter().map(Option::as_deref).collect();
    // Hidden, and what tracing's own macros expand to: `value_set` takes an
    // array, whose length a callsite read here does not give.
    to(&fields.value_set_all(&values));
}

/// Whether a visit met an error value.
struct Noted(bool);

impl Visit for Noted {
    fn record_error(&mut self, _: &Field, _: &(dyn Error + 'static)) {
        self.0 = true;
    }

    fn record_debug(&mut self, _: &Field, _: &dyn fmt::Debug) {}
}

/// One visit's values, owned, each at its field's index.
struct Kept(Vec<Option<Box<dyn Value>>>);

impl Kept {
    fn keep(&mut self, field: &Field, value: impl Value + 'static) {
        if let Some(slot) = self.0.get_mut(field.index()) {
            *slot = Some(Box::new(value));
        }
    }
}

impl Visit for Kept {
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.keep(field, value);
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.keep(field, value);
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.keep(field, value);
    }

    fn record_i128(&mut self, field: &Field, value: i128) {
        self.keep(field, value);
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.keep(field, value);
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.keep(field, value);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.keep(field, value.to_owned());
    }

    fn record_bytes(&mut self, field: &Field, value: &[u8]) {
        self.keep(field, Box::<[u8]>::from(value));
    }

    fn record_error(&mut self, field: &Field, value: &(dyn Error + 'static)) {
        self.keep(field, Box::<dyn Error>::from(SaidChain::of(value)));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.keep(field, display(format!("{value:?}")));
    }
}

/// An error value as a layer is handed it: its `Display` is what
/// [`error_message`](fn@crate::error_message) says of the whole chain, and its
/// sources are the causes beneath, each said alone, down to the link a driver
/// claims. For a reader that writes an error's `Display` and each of its
/// sources' apart: `error_message` of one would say its causes twice.
#[derive(Debug)]
struct SaidChain {
    text: String,
    beneath: Option<Box<Self>>,
}

impl SaidChain {
    /// `error`'s chain, read once.
    fn of(error: &(dyn Error + 'static)) -> Self {
        let links: Vec<String> = said_links(error).collect();
        Self {
            text: one_sentence(&links),
            beneath: links
                .into_iter()
                .skip(1)
                .filter(|cause| !cause.trim().is_empty())
                .rfold(None, |beneath, text| Some(Box::new(Self { text, beneath }))),
        }
    }
}

impl fmt::Display for SaidChain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl Error for SaidChain {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.beneath
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use tracing::Span;
    use tracing_subscriber::Registry;
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;
    use crate::SafeLink;

    /// What the undecoded payload quotes, which nothing handed on may hold.
    const QUOTED: &str = "sk_live_secret";

    /// What the decode failure says without it.
    const REPORT: &str = "invalid type: a string, expected u64 at line 1 column 16";

    #[derive(Debug, thiserror::Error)]
    #[error("the job failed")]
    struct JobFailed(#[source] serde_json::Error);

    fn failed() -> JobFailed {
        JobFailed(
            serde_json::from_str::<u64>(&format!("\"{QUOTED}\"")).expect_err("a string is no u64"),
        )
    }

    /// An error saying its first field, over the cause beneath it.
    #[derive(Debug, thiserror::Error)]
    #[error("{0}")]
    struct Over(&'static str, #[source] Box<dyn Error + Send + Sync>);

    /// A driver's error quoting a value in its sentence and again in its cause.
    #[derive(Debug, thiserror::Error)]
    #[error("row rejected: {0}")]
    struct Rejected(&'static str, #[source] Quoting);

    #[derive(Debug, thiserror::Error)]
    #[error("the server refused {0}")]
    struct Quoting(&'static str);

    /// The driver's sayer: a code, never the value.
    fn say_rejected(_: &Rejected) -> Option<String> {
        Some("row rejected R42".to_owned())
    }

    inventory::submit! { SafeLink::of(&say_rejected) }

    /// One event, span or record a layer was handed: each value as (visit
    /// method, field, value), and the parent it names.
    #[derive(Clone, Debug, Default, PartialEq)]
    struct Handed {
        values: Vec<(&'static str, &'static str, String)>,
        parent: Option<String>,
    }

    /// An error value as [`failed`] must be handed on: the sentence, then each
    /// cause alone.
    fn said_failure() -> Vec<(&'static str, &'static str, String)> {
        vec![(
            "error",
            "error",
            format!("the job failed: {REPORT} | {REPORT}"),
        )]
    }

    impl Handed {
        fn visited(
            record: impl FnOnce(&mut dyn Visit),
            parent: Option<&Id>,
            is_root: bool,
        ) -> Self {
            let mut handed = Self {
                values: Vec::new(),
                parent: match parent {
                    Some(id) => Some(id.into_u64().to_string()),
                    None => is_root.then(|| "root".to_owned()),
                },
            };
            record(&mut handed);
            handed
        }
    }

    impl Visit for Handed {
        fn record_f64(&mut self, field: &Field, value: f64) {
            self.values.push(("f64", field.name(), value.to_string()));
        }
        fn record_i64(&mut self, field: &Field, value: i64) {
            self.values.push(("i64", field.name(), value.to_string()));
        }
        fn record_u64(&mut self, field: &Field, value: u64) {
            self.values.push(("u64", field.name(), value.to_string()));
        }
        fn record_i128(&mut self, field: &Field, value: i128) {
            self.values.push(("i128", field.name(), value.to_string()));
        }
        fn record_u128(&mut self, field: &Field, value: u128) {
            self.values.push(("u128", field.name(), value.to_string()));
        }
        fn record_bool(&mut self, field: &Field, value: bool) {
            self.values.push(("bool", field.name(), value.to_string()));
        }
        fn record_str(&mut self, field: &Field, value: &str) {
            self.values.push(("str", field.name(), value.to_owned()));
        }
        fn record_bytes(&mut self, field: &Field, value: &[u8]) {
            self.values
                .push(("bytes", field.name(), value.escape_ascii().to_string()));
        }
        fn record_error(&mut self, field: &Field, value: &(dyn Error + 'static)) {
            let links: Vec<String> = std::iter::successors(Some(value), |&link| link.source())
                .map(ToString::to_string)
                .collect();
            self.values.push(("error", field.name(), links.join(" | ")));
        }
        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            self.values
                .push(("debug", field.name(), format!("{value:?}")));
        }
    }

    /// A layer keeping what it is handed.
    #[derive(Clone, Default)]
    struct Recording(Arc<Mutex<Vec<Handed>>>);

    impl Recording {
        fn keep(&self, handed: Handed) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(handed);
        }

        fn handed(&self) -> Vec<Handed> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    impl<S: Subscriber> Layer<S> for Recording {
        fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
            self.keep(Handed::visited(
                |visitor| attrs.record(visitor),
                attrs.parent(),
                attrs.is_root(),
            ));
        }
        fn on_record(&self, _: &Id, values: &Record<'_>, _: Context<'_, S>) {
            self.keep(Handed::visited(
                |visitor| values.record(visitor),
                None,
                false,
            ));
        }
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            self.keep(Handed::visited(
                |visitor| event.record(visitor),
                event.parent(),
                event.is_root(),
            ));
        }
    }

    /// What `file` files, as a layer reads it bare and beneath [`SaidErrors`].
    fn handed_by(file: impl FnOnce()) -> (Vec<Handed>, Vec<Handed>) {
        let (bare, beneath) = (Recording::default(), Recording::default());
        let subscriber = Registry::default()
            .with(bare.clone())
            .with(SaidErrors(beneath.clone()));
        tracing::subscriber::with_default(subscriber, file);
        (bare.handed(), beneath.handed())
    }

    #[test]
    fn an_error_value_is_said_on_an_event_on_a_span_as_it_opens_and_on_a_later_record() {
        let (_, handed) = handed_by(|| {
            let failed = failed();
            let failed = &failed as &(dyn Error + 'static);
            tracing::warn!(target: "probe", error = failed);
            drop(tracing::info_span!(target: "probe", "probe.step", error = failed));
            let span =
                tracing::info_span!(target: "probe", "probe.step", error = tracing::field::Empty);
            span.record("error", failed);
        });

        let values: Vec<_> = handed.into_iter().map(|handed| handed.values).collect();
        assert_eq!(
            values,
            [said_failure(), said_failure(), Vec::new(), said_failure()]
        );
    }

    #[test]
    fn every_other_value_beside_an_error_value_is_handed_on_as_it_was_recorded() {
        let (bare, beneath) = handed_by(|| {
            let failed = failed();
            tracing::warn!(
                target: "probe",
                ratio = 0.5_f64,
                signed = -5_i64,
                unsigned = 5_u64,
                wide = i128::MIN,
                widest = u128::MAX,
                whole = true,
                name = "a \"quoted\" name",
                raw = &b"\x00raw"[..],
                shown = %"shown",
                debugged = ?Some("debugged"),
                absent = None::<u64>,
                error = &failed as &(dyn Error + 'static),
                "probe work failed",
            );
        });

        let others = |handed: &[Handed]| -> Vec<_> {
            handed[0]
                .values
                .iter()
                .filter(|(method, ..)| *method != "error")
                .cloned()
                .collect()
        };
        assert_eq!(others(&beneath), others(&bare));
        let methods: Vec<_> = others(&beneath)
            .into_iter()
            .map(|(method, ..)| method)
            .collect();
        assert_eq!(
            methods,
            [
                "debug", "f64", "i64", "u64", "i128", "u128", "bool", "str", "bytes", "debug",
                "debug"
            ]
        );
    }

    #[test]
    fn an_event_and_a_span_holding_an_error_value_keep_their_parent() {
        let mut outer = None;
        let (bare, beneath) = handed_by(|| {
            let failed = failed();
            let failed = &failed as &(dyn Error + 'static);
            let parent = tracing::info_span!(target: "probe", "probe.outer");
            outer = parent.id();
            tracing::info_span!(target: "probe", "probe.current").in_scope(|| {
                tracing::warn!(target: "probe", parent: None::<Id>, error = failed);
                tracing::warn!(target: "probe", parent: &parent, error = failed);
                tracing::warn!(target: "probe", error = failed);
                let root: Span =
                    tracing::info_span!(target: "probe", parent: None::<Id>, "probe.step", error = failed);
                let child =
                    tracing::info_span!(target: "probe", parent: &parent, "probe.step", error = failed);
                let current = tracing::info_span!(target: "probe", "probe.step", error = failed);
                drop((root, child, current));
            });
        });

        let parents = |handed: Vec<Handed>| -> Vec<_> {
            handed
                .into_iter()
                .skip(2)
                .map(|handed| handed.parent)
                .collect()
        };
        let outer = outer.map(|id| id.into_u64().to_string());
        let each = [Some("root".to_owned()), outer, None];
        assert!(each[1].is_some(), "the outer span has an id");
        let expected = [each.clone(), each].concat();
        assert_eq!(parents(bare), expected);
        assert_eq!(parents(beneath), expected);
    }

    /// What `error`'s [`SaidChain`] says, then what each of its sources does.
    fn chain_of(error: &(dyn Error + 'static)) -> (String, Vec<String>) {
        let chain = SaidChain::of(error);
        let beneath = std::iter::successors(chain.source(), |&cause| cause.source())
            .map(ToString::to_string)
            .collect();
        (chain.to_string(), beneath)
    }

    #[test]
    fn a_said_chain_says_the_sentence_then_hands_out_each_cause_alone() {
        let error = Over(
            "the queue backend failed",
            Over(
                "pool timed out",
                Over(" ", std::io::Error::other("timed out").into()).into(),
            )
            .into(),
        );
        assert_eq!(
            chain_of(&error),
            (
                crate::error_message(&error),
                vec!["pool timed out".to_owned(), "timed out".to_owned()]
            )
        );
        let alone = std::io::Error::other("boom");
        assert_eq!(chain_of(&alone), ("boom".to_owned(), Vec::new()));
    }

    #[test]
    fn a_said_chain_quotes_no_value_a_link_holds() {
        let claimed = Over(
            "the import failed",
            Rejected(QUOTED, Quoting(QUOTED)).into(),
        );
        assert_eq!(
            chain_of(&claimed),
            (
                "the import failed: row rejected R42".to_owned(),
                vec!["row rejected R42".to_owned()]
            ),
            "it ends at the link its driver claims"
        );
        let undecoded = failed();
        assert_eq!(
            chain_of(&undecoded),
            (format!("the job failed: {REPORT}"), vec![REPORT.to_owned()])
        );
        for error in [&claimed as &(dyn Error + 'static), &undecoded] {
            let debugged = format!("{:?}", SaidChain::of(error));
            assert!(!debugged.contains(QUOTED), "{debugged}");
        }
    }
}
