//! One line per unit of work, and the vocabulary every edge files it with.
//!
//! A unit's canonical name is `<edge>.<unit>` for a framework edge's,
//! `lifecycle.<unit>` for the kernel's, `testing.<unit>` for the test
//! harness's, `orm.<unit>` for the ORM's and `<crate>.<unit>` for any other
//! crate's, declared once as a [`Unit`] through [`unit!`](macro@crate::unit)
//! by the crate it belongs to, and read by
//! [`operation_span!`](crate::operation_span) and
//! [`operation_line!`](crate::operation_line).
//!
//! Field names on a line are flat, never dotted: `tracing`'s grammar is
//! ambiguous on a dotted name beside a path target such as [`TARGET`], so
//! `ws.event = %event` does not compile on the line.

use std::sync::OnceLock;
use std::time::Instant;

use crate::duration_histogram::DurationHistogram;
use crate::edge::Edge;

/// The target every operation line is emitted on, whichever edge files it;
/// `nest_rs::operation=off` silences every edge's line at once.
///
/// It may not prefix another target: `EnvFilter` matches with `starts_with` on
/// the raw string (`.claude/decisions/operation-target.md`).
pub const TARGET: &str = "nest_rs::operation";

/// OpenTelemetry's `SpanKind`, which [`operation_span!`](crate::operation_span)
/// records as `otel.kind`; only the kinds this framework emits are declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// Work this process accepted from somewhere else — an HTTP request, a WS
    /// message, an MCP operation, a GraphQL subscription.
    Server,
    /// Work taken off a queue and run here.
    Consumer,
    /// Work with no caller and no wire — a scheduled tick, an in-process event.
    Internal,
}

impl Kind {
    /// The word `otel.kind` is read as.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Consumer => "consumer",
            Self::Internal => "internal",
        }
    }
}

/// One unit of work: its canonical name, the target its span is emitted on, its
/// [`Kind`] and, for a framework edge's, its [`Edge`].
///
/// Declared only through [`unit!`](macro@crate::unit); the accessors are `const` so
/// the reading macros can put them in `tracing`'s static callsite metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    name: &'static str,
    target: &'static str,
    kind: Kind,
    edge: Option<Edge>,
    duration: Option<&'static DurationHistogram>,
}

impl Unit {
    /// The canonical `<edge>.<unit>`, `lifecycle.<unit>`, `testing.<unit>`,
    /// `orm.<unit>` or `<crate>.<unit>` name: the span's name, the line's
    /// `name:` and its `message`.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The span target: `nest_rs::<edge>` for an edge's unit,
    /// `nest_rs::lifecycle` for the kernel's, `nest_rs::testing` for the test
    /// harness's, `nest_rs::orm` for the ORM's, the declaring crate's own for
    /// any other.
    pub const fn target(&self) -> &'static str {
        self.target
    }

    /// OpenTelemetry's span kind for this unit.
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// The framework edge that dispatches this unit, read off its name when
    /// [`unit!`](macro@crate::unit) declared it; `None` for a unit no edge
    /// dispatches.
    pub const fn edge(&self) -> Option<Edge> {
        self.edge
    }

    /// The histogram this unit's duration is recorded in, when its edge's
    /// telemetry conventions name one.
    pub const fn duration(&self) -> Option<&'static DurationHistogram> {
        self.duration
    }
}

/// The crate that declares the kernel's units.
const KERNEL: &str = "nest-rs-core";

/// The first segment of every kernel unit, and the tail of its target.
const KERNEL_WORD: &str = "lifecycle";

/// The first segments of the units a framework crate declares and no edge
/// dispatches: the one a test runs a service in, the one a seeder runs in.
/// `nest-rs-<word>` declares each on `nest_rs::<word>`, as an edge's.
const UNDISPATCHED: [&str; 2] = ["testing", "orm"];

/// `operation_log` is public: its tier-2 items live here, reached only
/// through the crate's `__private`.
pub(crate) mod __private {
    use super::{
        EVERY_UNIT, Edge, KERNEL, KERNEL_WORD, Kind, SPAN_RENAME, SpanRename, UNDISPATCHED,
        UNIT_END, Unit, UnitEnd, eq_bytes, is_crate_root, is_edge_root, is_lib_name,
    };

    /// Whether `a` and `b` are the same string, where a `const` needs to know.
    pub const fn str_eq(a: &str, b: &str) -> bool {
        a.len() == b.len() && eq_bytes(a.as_bytes(), 0, b.as_bytes(), 0, a.len())
    }

    /// Seed what renames a unit's span its edge names late
    /// ([`record_name`](super::record_name)). Called once, at boot, by the
    /// observability stack — never by an application.
    pub fn set_span_rename(rename: SpanRename) {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "seeded once at boot; a second install keeps the first"
        )]
        let _ = SPAN_RENAME.set(rename);
    }

    /// Forget the cause the unit's span `span` is or sits under kept
    /// ([`record_cause`](super::record_cause)): its edge cut it at its
    /// deadline, which no sentence explains, so the error it then records says
    /// its class alone. Called by an edge where it cuts a unit.
    pub fn forget_cause(span: &tracing::Span) {
        super::take_cause(span);
    }

    /// Seed what runs as each unit ends ([`record_end`](super::record_end)):
    /// for `every_unit`, or for a unit declaring a duration alone. Called once,
    /// at boot, by the observability stack — never by an application.
    pub fn set_unit_end(end: UnitEnd, every_unit: bool) {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "seeded once at boot; a second install keeps the first"
        )]
        let _ = UNIT_END.set(end);
        EVERY_UNIT.store(every_unit, std::sync::atomic::Ordering::Relaxed);
    }

    /// Evaluated in a `const` by [`unit!`](macro@crate::unit), which passes the
    /// declaring crate as `owner`: a framework edge's unit, a kernel unit, or
    /// any other crate's under its own name.
    #[expect(
        clippy::panic,
        reason = "only ever evaluated in a const, where a panic is the compile error naming the refused fact"
    )]
    pub const fn declare_unit(
        owner: &str,
        target: &'static str,
        kind: Kind,
        name: &'static str,
    ) -> Unit {
        let bytes = name.as_bytes();
        let mut i = 0;
        let mut dots = 0;
        let mut dot = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'a'..=b'z' | b'_' => {}
                // A crate name carries digits (`nestrs-s3`); a unit word does not.
                b'0'..=b'9' if dots == 0 => {}
                b'.' => {
                    dots += 1;
                    dot = i;
                }
                _ => panic!(
                    "a unit name is lowercase ASCII words, `<edge|crate>.<unit>`, with digits \
                     only in the crate's segment"
                ),
            }
            i += 1;
        }
        if dots != 1 || dot == 0 || dot == bytes.len() - 1 {
            panic!("a unit name is `<edge|crate>.<unit>`: one dot, a word on each side");
        }
        if !bytes[0].is_ascii_lowercase() {
            panic!(
                "a unit name is lowercase ASCII words, `<edge|crate>.<unit>`, with digits only in \
                 the crate's segment"
            );
        }

        if is_edge_root(KERNEL_WORD, "", name) {
            if !is_lib_name(owner, KERNEL, KERNEL.len()) {
                panic!("the `lifecycle` units are the kernel's, declared by `nest-rs-core`");
            }
            if !is_edge_root(target, "nest_rs::", name) {
                panic!("a kernel unit is emitted on `nest_rs::lifecycle`");
            }
            return Unit {
                name,
                target,
                kind,
                edge: None,
                duration: None,
            };
        }

        let mut known = None;
        let mut e = 0;
        while e < Edge::ALL.len() {
            let word = Edge::ALL[e].as_str();
            if word.len() == dot && eq_bytes(word.as_bytes(), 0, bytes, 0, dot) {
                known = Some(Edge::ALL[e]);
            }
            e += 1;
        }
        let framework = is_framework_crate(owner);
        if known.is_some() || is_undispatched(name) {
            if !framework {
                panic!(
                    "the first word of that unit is the framework's: name the unit after your \
                     crate, `<crate>.<unit>`"
                );
            }
            if !is_edge_root(target, "nest_rs::", name) {
                panic!("a unit is emitted on the target of its first word, `nest_rs::<word>`");
            }
            if !is_edge_root(owner, "nest-rs-", name) {
                panic!("a unit is declared by the crate of its first word, `nest-rs-<word>`");
            }
            return Unit {
                name,
                target,
                kind,
                edge: known,
                duration: None,
            };
        }

        let named_after_owner = is_lib_name(owner, name, dot);
        if framework {
            if named_after_owner {
                panic!(
                    "the `nest-rs-` prefix is the framework's: a package is named \
                     `nestrs-<subject>` and declares `<its crate>.<unit>`"
                );
            }
            panic!(
                "a unit's edge is one of the closed edge vocabulary in \
                 `nest_rs::core::Edge::ALL`"
            );
        }
        if !named_after_owner {
            panic!("a unit is declared by the crate it is named after, `<crate>.<unit>`");
        }
        if !is_crate_root(target, name, dot) {
            panic!(
                "a package's unit is emitted on its crate's own target, `<crate>` or \
                 `<crate>::<concern>`"
            );
        }
        Unit {
            name,
            target,
            kind,
            edge: None,
            duration: None,
        }
    }

    /// `unit`, its duration recorded in `duration` — evaluated in a `const` by
    /// [`unit!`](macro@crate::unit)'s `duration:`.
    pub const fn measured_unit(
        unit: Unit,
        duration: &'static crate::duration_histogram::DurationHistogram,
    ) -> Unit {
        Unit {
            duration: Some(duration),
            ..unit
        }
    }

    /// Whether `krate`, the crate a reading macro expands in, declared `unit`.
    pub const fn unit_opened_by(unit: &Unit, krate: &str) -> bool {
        if unit.edge.is_some() || is_undispatched(unit.name) {
            return is_edge_root(krate, "nest-rs-", unit.name);
        }
        if is_edge_root(KERNEL_WORD, "", unit.name) {
            return is_lib_name(krate, KERNEL, KERNEL.len());
        }
        let mut dot = 0;
        while unit.name.as_bytes()[dot] != b'.' {
            dot += 1;
        }
        is_lib_name(krate, unit.name, dot)
    }

    /// Whether the first word of `name` is one of [`UNDISPATCHED`].
    const fn is_undispatched(name: &str) -> bool {
        let mut word = 0;
        while word < UNDISPATCHED.len() {
            if is_edge_root(UNDISPATCHED[word], "", name) {
                return true;
            }
            word += 1;
        }
        false
    }

    /// Whether `owner`, read as a library name (`-` as `_`), is the
    /// framework's: `nest_rs` itself or `nest_rs_<subject>`.
    const fn is_framework_crate(owner: &str) -> bool {
        let (owner, framework) = (owner.as_bytes(), b"nest_rs");
        if owner.len() < framework.len() {
            return false;
        }
        let mut i = 0;
        while i < owner.len() {
            let byte = if owner[i] == b'-' { b'_' } else { owner[i] };
            if i == framework.len() {
                return byte == b'_';
            }
            if byte != framework[i] {
                return false;
            }
            i += 1;
        }
        true
    }

    /// The methods the HTTP conventions know, spelled as they spell them.
    pub const KNOWN_VERBS: [&str; 10] = [
        "CONNECT", "DELETE", "GET", "HEAD", "OPTIONS", "PATCH", "POST", "PUT", "QUERY", "TRACE",
    ];

    /// `verb` as the HTTP conventions spell it, if it is one of the methods they
    /// know; methods are case-sensitive.
    pub fn known_verb(verb: &str) -> Option<&'static str> {
        KNOWN_VERBS.into_iter().find(|known| *known == verb)
    }

    /// `version` as the conventions write `network.protocol.version` (`1.1`, `2`),
    /// a request's or an answer's.
    pub fn protocol_version(version: http::Version) -> Option<&'static str> {
        match version {
            http::Version::HTTP_09 => Some("0.9"),
            http::Version::HTTP_10 => Some("1.0"),
            http::Version::HTTP_11 => Some("1.1"),
            http::Version::HTTP_2 => Some("2"),
            http::Version::HTTP_3 => Some("3"),
            _ => None,
        }
    }
}

/// `whole == prefix + <the edge of name>`; `name` must hold a dot.
const fn is_edge_root(whole: &str, prefix: &str, name: &str) -> bool {
    let (whole, prefix, name) = (whole.as_bytes(), prefix.as_bytes(), name.as_bytes());
    let mut edge = 0;
    while name[edge] != b'.' {
        edge += 1;
    }
    whole.len() == prefix.len() + edge
        && eq_bytes(whole, 0, prefix, 0, prefix.len())
        && eq_bytes(whole, prefix.len(), name, 0, edge)
}

/// Whether `krate`, read as a library name (`-` as `_`), is `lib[..len]` read
/// the same way.
const fn is_lib_name(krate: &str, lib: &str, len: usize) -> bool {
    let (krate, lib) = (krate.as_bytes(), lib.as_bytes());
    if krate.len() != len || len > lib.len() {
        return false;
    }
    let mut i = 0;
    while i < krate.len() {
        let byte = if krate[i] == b'-' { b'_' } else { krate[i] };
        let want = if lib[i] == b'-' { b'_' } else { lib[i] };
        if byte != want {
            return false;
        }
        i += 1;
    }
    true
}

/// Whether `target` is the crate `name[..dot]` names, or a path under it —
/// `nestrs_kafka` or `nestrs_kafka::consumer`, never `nestrs_kafka_streams`.
const fn is_crate_root(target: &str, name: &str, dot: usize) -> bool {
    let (target, name) = (target.as_bytes(), name.as_bytes());
    if target.len() < dot || !eq_bytes(target, 0, name, 0, dot) {
        return false;
    }
    target.len() == dot
        || (target.len() > dot + 2 && target[dot] == b':' && target[dot + 1] == b':')
}

/// `a[at_a..at_a + len] == b[at_b..at_b + len]`; the caller checks both lengths.
pub(crate) const fn eq_bytes(a: &[u8], at_a: usize, b: &[u8], at_b: usize, len: usize) -> bool {
    let mut i = 0;
    while i < len {
        if a[at_a + i] != b[at_b + i] {
            return false;
        }
        i += 1;
    }
    true
}

/// The unit of work completed as asked.
pub const OK: &str = "ok";
/// It returned an error, or was refused. The edge's own fields say which.
pub const ERROR: &str = "error";
/// Developer code unwound.
pub const PANIC: &str = "panic";
/// It was stopped before it settled — by its caller, at the shutdown signal, or
/// when the shutdown window closed — and what it had not yet done stays undone.
///
/// No handler's return says it: an edge files it from the [`FiledOnce`]
/// dropped with the unit's future.
pub const CANCELLED: &str = "cancelled";

/// What the HTTP edge and the outbound client read of a message in the
/// conventions' words is tier 2 (`decisions/visibility-tiers.md`).
///
/// ```compile_fail,E0425
/// let _ = nest_rs_core::operation_log::KNOWN_VERBS;
/// ```
///
/// ```compile_fail,E0425
/// let _ = nest_rs_core::operation_log::known_verb;
/// ```
///
/// ```compile_fail,E0425
/// let _ = nest_rs_core::operation_log::protocol_version;
/// ```
#[cfg(doctest)]
struct HttpReadingsAreTierTwo;

/// Not an outcome: the word a line names what a client addressed with when
/// the server declares no name for it — a method outside the HTTP conventions'
/// known set, an event no handler serves, a tool no host declares — since the
/// client's own word is its value. OpenTelemetry's HTTP conventions spell it so
/// for a method they do not know.
pub const OTHER: &str = "_OTHER";

/// Record on `unit`'s span that it ended, and how, where OpenTelemetry reads
/// it: `None` for an answer whose own status says it — an HTTP request that
/// answered.
///
/// An outcome but [`OK`] becomes the span's `error.type` and an `Error` status,
/// described by the cause the unit kept ([`record_cause`]) unless it is
/// [`CANCELLED`].
/// [`operation_line!`](crate::operation_line) calls it; an edge calls it directly
/// only where it ends a unit without filing a line.
pub fn record_outcome<'a>(unit: &Unit, span: &tracing::Span, outcome: impl Into<Option<&'a str>>) {
    match outcome.into() {
        None | Some(OK) => {}
        Some(CANCELLED) => record_class(span, CANCELLED),
        Some(outcome) => record_error(span, outcome),
    }
    record_end(unit, span);
}

/// Record the name a unit's span is exported under, once its edge knows it —
/// the route a request matched — as `otel.name`, which an observability stack
/// reads; one that started the span as it opened renames it, a late field
/// being lost on a started span.
pub fn record_name(span: &tracing::Span, name: std::fmt::Arguments<'_>) {
    match SPAN_RENAME.get() {
        Some(rename) => {
            let name = name.to_string();
            span.record(OTEL_NAME, name.as_str());
            rename(span, name);
        }
        None => {
            span.record(OTEL_NAME, tracing::field::display(name));
        }
    }
}

const OTEL_NAME: &str = "otel.name";

/// What an observability stack does to a unit's span its edge names late.
type SpanRename = fn(&tracing::Span, String);

static SPAN_RENAME: OnceLock<SpanRename> = OnceLock::new();

/// Record on `unit`'s span that it ended — its answer given, its work settled
/// — so the duration it declares stops here, whatever still holds the span
/// open: a child span, work carried past the answer; and so its span says
/// what its observability stack counted of it.
///
/// [`record_outcome`] calls it; an edge recording its outcome's class itself
/// calls it once the class is recorded.
pub fn record_end(unit: &Unit, span: &tracing::Span) {
    if (unit.duration().is_some() || EVERY_UNIT.load(std::sync::atomic::Ordering::Relaxed))
        && let Some(end) = UNIT_END.get()
    {
        end(unit, span);
    }
}

/// What an observability stack does as a unit ends.
type UnitEnd = fn(&Unit, &tracing::Span);

static UNIT_END: OnceLock<UnitEnd> = OnceLock::new();

/// Whether [`UNIT_END`] runs for every unit, or for a unit declaring a
/// duration alone: a stack counting nothing else costs no other unit a call.
static EVERY_UNIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Record on a unit's span that it ended in an error of class `error_type`,
/// and why: the cause [`record_cause`] kept for it, if any.
///
/// For a class finer than the outcome word: an HTTP `5xx` records its status
/// code, as OpenTelemetry's HTTP conventions ask.
pub fn record_error(span: &tracing::Span, error_type: &str) {
    record_class(span, error_type);
    // After the class: before its span starts, the exporter keeps the status
    // written last.
    if let Some(said) = take_cause(span) {
        span.record(STATUS_DESCRIPTION, said.as_str());
    }
}

/// The class alone: all a unit stopped before it settled records, since no
/// sentence explains the stop and a cause kept for a failure it answered past
/// is no reason for it.
fn record_class(span: &tracing::Span, error_type: &str) {
    span.record(ERROR_TYPE, error_type);
    span.record(STATUS_CODE, STATUS_ERROR);
}

/// Keep on the unit `span` opened why it failed — the sentence its failure
/// line files as `error`, or the one its panic line files — for the status
/// description OpenTelemetry exports beside the `Error` status.
///
/// It is written once the unit records its error ([`record_error`]): a unit
/// that answers past the failure — a `5xx` rendered and dropped, a failure a
/// layer answered `2xx` — describes nothing, and a unit stopped first
/// ([`CANCELLED`]) neither. A later cause replaces an earlier one, so the
/// failure the unit ended on is the one described. A span no unit opened — one
/// the app's own code entered — keeps it on the nearest unit's span above it.
/// Without the `logging` feature, which reads the registry the framework's
/// subscriber is built on, nothing is kept.
pub fn record_cause(span: &tracing::Span, said: &str) {
    keep_cause(span, said);
}

/// The cause a unit's span keeps until its error is recorded.
#[cfg(feature = "logging")]
struct Cause(String);

/// [`record_cause`] on the registry: the unit's span `span` is or sits under
/// keeps `said`.
#[cfg(feature = "logging")]
fn keep_cause(span: &tracing::Span, said: &str) {
    on_unit_span(span, |unit| unit.replace(Cause(said.to_owned())));
}

/// The cause the unit's span `span` is or sits under kept, taken: a unit's
/// error is described once.
#[cfg(feature = "logging")]
fn take_cause(span: &tracing::Span) -> Option<String> {
    let Cause(said) = on_unit_span(span, |unit| unit.remove::<Cause>()).flatten()?;
    Some(said)
}

/// `read` over the extensions of the nearest span at or above `span` that
/// declares the description, a unit's, read off the registry the framework's
/// subscriber is built on.
#[cfg(feature = "logging")]
fn on_unit_span<T>(
    span: &tracing::Span,
    read: impl FnOnce(&mut tracing_subscriber::registry::ExtensionsMut<'_>) -> T,
) -> Option<T> {
    use tracing_subscriber::registry::LookupSpan as _;

    span.with_subscriber(|(id, dispatch)| {
        let registry = dispatch.downcast_ref::<tracing_subscriber::Registry>()?;
        let unit = registry.span(id)?.scope().find(|above| {
            above
                .metadata()
                .fields()
                .field(STATUS_DESCRIPTION)
                .is_some()
        })?;
        Some(read(&mut unit.extensions_mut()))
    })
    .flatten()
}

#[cfg(not(feature = "logging"))]
fn keep_cause(_: &tracing::Span, _: &str) {}

#[cfg(not(feature = "logging"))]
fn take_cause(_: &tracing::Span) -> Option<String> {
    None
}

const ERROR_TYPE: &str = "error.type";

const STATUS_CODE: &str = "otel.status_code";

/// What `tracing-opentelemetry` exports as the span's status description.
const STATUS_DESCRIPTION: &str = "otel.status_description";

/// `tracing-opentelemetry` reads it case-insensitively; the conventions spell it `Error`.
const STATUS_ERROR: &str = "error";

/// The field name every operation line files [`duration_ms`] under.
pub const DURATION_MS: &str = "duration_ms";

/// Digits after the decimal point when [`DURATION_MS`] is rendered for a human;
/// equal to [`duration_ms`]'s resolution.
pub const DURATION_DECIMALS: usize = 3;

/// Elapsed milliseconds at microsecond resolution.
pub fn duration_ms(start: Instant) -> f64 {
    (start.elapsed().as_secs_f64() * 1e6).round() / 1e3
}

/// One unit's operation line, as the crate declaring the unit files it —
/// through [`operation_line!`](crate::operation_line), inside the unit's
/// correlation — held by a [`FiledOnce`].
pub trait Line {
    /// File the line, its unit ended on `outcome`.
    fn file(&mut self, outcome: &'static str);
}

/// Whose unwind a [`FiledOnce`] dropped while its thread unwinds reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unwinding {
    /// Nothing but its unit shares the future the line drops with, so an
    /// unwind dropping it is the unit's — its code's, or the edge's carrying
    /// it: it files [`PANIC`].
    Own,
    /// The unit contains its own unwind and files it, so one dropping the line
    /// is another's — a sibling's sharing its future, as a GraphQL selection's
    /// fields do: it files [`CANCELLED`].
    Shared,
}

/// A unit's line, filed exactly once: by [`file`](Self::file) with the
/// outcome the unit ended on, or, dropped first with the unit's future, as
/// [`CANCELLED`] — [`PANIC`] for an unwind its [`Unwinding`] says is the
/// unit's own.
///
/// A unit that does not settle files its line all the same; what the line
/// carries is read through the guard.
#[derive(Debug)]
pub struct FiledOnce<L: Line> {
    line: L,
    unwinding: Unwinding,
    filed: bool,
}

impl<L: Line> FiledOnce<L> {
    /// Hold `line` until its unit ends, an unwind dropping it read as
    /// `unwinding` says.
    pub const fn new(line: L, unwinding: Unwinding) -> Self {
        Self {
            line,
            unwinding,
            filed: false,
        }
    }

    /// File the line, its unit ended on `outcome`.
    pub fn file(mut self, outcome: &'static str) {
        self.filed = true;
        self.line.file(outcome);
    }
}

impl<L: Line> std::ops::Deref for FiledOnce<L> {
    type Target = L;

    fn deref(&self) -> &L {
        &self.line
    }
}

impl<L: Line> std::ops::DerefMut for FiledOnce<L> {
    fn deref_mut(&mut self) -> &mut L {
        &mut self.line
    }
}

impl<L: Line> Drop for FiledOnce<L> {
    fn drop(&mut self) {
        if self.filed {
            return;
        }
        let outcome = match self.unwinding {
            Unwinding::Own if std::thread::panicking() => PANIC,
            Unwinding::Own | Unwinding::Shared => CANCELLED,
        };
        self.line.file(outcome);
    }
}

/// Declare one [`Unit`] of this crate —
/// `pub const REQUEST: Unit = nest_rs_core::unit!("http.request", target:
/// crate::target::HTTP, kind: Server);`, compiled in `nest_rs_http::unit`'s
/// example — and, after `duration:`, the [`DurationHistogram`] its edge's telemetry
/// conventions record it in.
///
/// The declaring crate (`CARGO_PKG_NAME`, `-` read as `_`) decides the tier:
///
/// - **a framework edge**, `nest-rs-<edge>`, declares `<edge>.<unit>` on
///   `nest_rs::<edge>`, with `<edge>` in [`Edge::ALL`];
/// - **the kernel**, `nest-rs-core`, declares `lifecycle.<unit>` on
///   `nest_rs::lifecycle`;
/// - **the test harness**, `nest-rs-testing`, declares `testing.<unit>` on
///   `nest_rs::testing`, and **the ORM**, `nest-rs-orm`, `orm.<unit>` on
///   `nest_rs::orm`;
/// - **any other crate** declares `<its library name>.<unit>` on its own
///   target, the library name or a path under it: `nestrs-kafka` declares
///   `nestrs_kafka.message` on `nestrs_kafka` or `nestrs_kafka::consumer`.
///
/// Refused at compile time, each with its own sentence: a name off the grammar
/// (lowercase words, one dot, digits only in the crate's segment), a target
/// outside the tier's, an edge word, `lifecycle`, `testing` or `orm` from a
/// crate that does not own it, a unit named after another crate, and a package
/// taking the framework's `nest-rs-` prefix, in either spelling, or its
/// `nest-rs` name.
#[macro_export]
macro_rules! unit {
    ($name:literal, target: $target:expr, kind: $kind:ident $(,)?) => {{
        const __UNIT: $crate::operation_log::Unit = $crate::__private::declare_unit(
            ::core::env!("CARGO_PKG_NAME"),
            $target,
            $crate::operation_log::Kind::$kind,
            $name,
        );
        __UNIT
    }};
    ($name:literal, target: $target:expr, kind: $kind:ident, duration: $duration:expr $(,)?) => {{
        const __UNIT: $crate::operation_log::Unit = $crate::__private::measured_unit(
        $crate::unit!($name, target: $target, kind: $kind),
            &$duration,
        );
        __UNIT
    }};
}

/// File the operation line of `$unit` — the one line per unit of work — and
/// record its outcome on the unit's span — compiled in `nest_rs_http::unit`'s
/// example.
///
/// `outcome` is one of [`OK`], [`ERROR`], [`PANIC`], [`CANCELLED`], or an
/// `Option` of one; the fields after `started` are the declaring crate's own.
/// A unit another crate declared is refused at compile time. Whichever crate
/// declared it, the line is filed on [`TARGET`].
///
/// Call it inside the unit's correlation (`RequestContinuation::enter`) and
/// outside its span, so the line carries the unit's ids and is nobody's child.
///
/// The line is filed at `info`.
#[macro_export]
macro_rules! operation_line {
    (@settle $unit:path, $span:expr, $outcome:expr) => {{
        const _: () = ::core::assert!(
            $crate::__private::unit_opened_by(&$unit, ::core::env!("CARGO_PKG_NAME")),
            "a unit's line is filed only by the crate that declares the unit",
        );
        let __outcome: ::core::option::Option<&'static str> = ::core::convert::Into::into($outcome);
        $crate::operation_log::record_outcome(&$unit, $span, __outcome);
        __outcome
    }};
    (@file $level:ident, $unit:path, $outcome:ident, $started:expr $(, $($field:tt)*)?) => {
        $crate::tracing::$level!(
            name: $unit.name(),
            target: $crate::operation_log::TARGET,
            message = $unit.name(),
            outcome = $outcome,
            { $crate::operation_log::DURATION_MS } = $crate::operation_log::duration_ms($started),
            $($($field)*)?
        )
    };
    // The observability rule's one exception to `info`: a health probe's
    // request answered `2xx`, filed by `nest-rs-http` alone.
    (@debug $debug:expr, $unit:path, span: $span:expr, outcome: $outcome:expr, started: $started:expr $(, $($field:tt)*)?) => {{
        let __outcome = $crate::operation_line!(@settle $unit, $span, $outcome);
        if $debug {
            $crate::operation_line!(@file debug, $unit, __outcome, $started $(, $($field)*)?);
        } else {
            $crate::operation_line!(@file info, $unit, __outcome, $started $(, $($field)*)?);
        }
    }};
    ($unit:path, span: $span:expr, outcome: $outcome:expr, started: $started:expr $(, $($field:tt)*)?) => {{
        let __outcome = $crate::operation_line!(@settle $unit, $span, $outcome);
        $crate::operation_line!(@file info, $unit, __outcome, $started $(, $($field)*)?);
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many units the seeded hook was called for.
    static ENDED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn count_end(_: &Unit, _: &tracing::Span) {
        ENDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// A stack timing durations alone costs a unit declaring none no call.
    #[test]
    fn a_hook_for_measured_units_is_not_called_for_a_unit_declaring_no_duration() {
        __private::set_unit_end(count_end, false);
        record_end(&crate::unit::HOOK, &tracing::Span::none());
        assert_eq!(ENDED.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn a_hook_for_every_unit_is_called_for_a_unit_declaring_no_duration() {
        __private::set_unit_end(count_end, true);
        record_end(&crate::unit::HOOK, &tracing::Span::none());
        assert_eq!(ENDED.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn the_duration_keeps_microseconds_rather_than_rounding_to_zero() {
        let start = Instant::now();
        let elapsed = duration_ms(start);
        assert!(elapsed >= 0.0, "{elapsed}");
        assert!(elapsed < 1000.0, "a no-op cannot take a second: {elapsed}");
        assert_eq!(
            elapsed,
            (elapsed * 1000.0).round() / 1000.0,
            "resolution is the microsecond",
        );
    }

    #[test]
    fn the_span_kinds_are_spelled_as_otel_reads_them() {
        assert_eq!(Kind::Server.as_str(), "server");
        assert_eq!(Kind::Consumer.as_str(), "consumer");
        assert_eq!(Kind::Internal.as_str(), "internal");
    }

    /// A line keeping each outcome it is filed with.
    struct Kept(std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>);

    impl Line for Kept {
        fn file(&mut self, outcome: &'static str) {
            self.0.borrow_mut().push(outcome);
        }
    }

    fn kept() -> (Kept, std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>) {
        let filed = std::rc::Rc::default();
        (Kept(std::rc::Rc::clone(&filed)), filed)
    }

    #[test]
    fn a_line_filed_with_its_outcome_is_filed_once() {
        for unwinding in [Unwinding::Own, Unwinding::Shared] {
            let (line, filed) = kept();
            FiledOnce::new(line, unwinding).file(ERROR);
            assert_eq!(*filed.borrow(), [ERROR], "{unwinding:?}");
        }
    }

    #[test]
    fn a_line_dropped_before_it_is_filed_files_cancelled() {
        for unwinding in [Unwinding::Own, Unwinding::Shared] {
            let (line, filed) = kept();
            drop(FiledOnce::new(line, unwinding));
            assert_eq!(*filed.borrow(), [CANCELLED], "{unwinding:?}");
        }
    }

    #[test]
    fn an_unwind_dropping_a_line_files_panic_only_where_it_is_the_units_own() {
        for (unwinding, outcome) in [(Unwinding::Own, PANIC), (Unwinding::Shared, CANCELLED)] {
            let (line, filed) = kept();
            let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _line = FiledOnce::new(line, unwinding);
                panic!("the unit unwinds");
            }));
            assert!(unwound.is_err());
            assert_eq!(*filed.borrow(), [outcome], "{unwinding:?}");
        }
    }

    #[test]
    fn the_outcome_words_are_distinct() {
        let words = [OK, ERROR, PANIC, CANCELLED];
        let distinct: std::collections::BTreeSet<&str> = words.into_iter().collect();
        assert_eq!(distinct.len(), words.len());
    }

    /// Run at run time so each refusal is asserted on its own; the compile-time
    /// refusal is `nest-rs-macro-hygiene`'s trybuild suite.
    fn declare(owner: &str, target: &'static str, name: &'static str) -> Result<Unit, String> {
        std::panic::catch_unwind(|| __private::declare_unit(owner, target, Kind::Server, name))
            .map_err(|payload| crate::panic::panic_message(payload.as_ref()))
    }

    #[test]
    fn every_edge_declares_a_unit_from_its_own_crate_on_its_own_target() {
        for edge in Edge::ALL.iter().map(|edge| edge.as_str()) {
            let owner = format!("nest-rs-{edge}");
            let target: &'static str = format!("nest_rs::{edge}").leak();
            let name: &'static str = format!("{edge}.some_unit").leak();
            let unit = declare(&owner, target, name).expect("a well-formed unit");
            assert_eq!(
                (unit.name(), unit.target(), unit.kind()),
                (name, target, Kind::Server)
            );
            assert!(__private::unit_opened_by(&unit, &owner));
            assert!(!__private::unit_opened_by(&unit, "nest-rs-redis"));
            assert!(!__private::unit_opened_by(&unit, &format!("{owner}-tests")));
        }
    }

    #[test]
    fn every_edge_spells_the_vocabulary_in_order() {
        let spelled: Vec<&str> = Edge::ALL.iter().map(|edge| edge.as_str()).collect();
        assert_eq!(
            spelled,
            [
                "http", "graphql", "ws", "queue", "schedule", "mcp", "events"
            ]
        );
    }

    #[test]
    fn a_declared_unit_knows_its_edge() {
        for &edge in Edge::ALL {
            let owner = format!("nest-rs-{}", edge.as_str());
            let target: &'static str = format!("nest_rs::{}", edge.as_str()).leak();
            let name: &'static str = format!("{}.some_unit", edge.as_str()).leak();
            let unit = declare(&owner, target, name).expect("a well-formed unit");
            assert_eq!(unit.edge(), Some(edge), "{name}");
        }
    }

    #[test]
    fn any_other_crate_declares_a_unit_under_its_own_name_on_its_own_target() {
        for (owner, target, name) in [
            ("nestrs-kafka", "nestrs_kafka", "nestrs_kafka.message"),
            (
                "nestrs-kafka",
                "nestrs_kafka::consumer",
                "nestrs_kafka.message",
            ),
            ("nestrs-s3", "nestrs_s3", "nestrs_s3.upload"),
            ("features", "features::sync", "features.sync"),
        ] {
            let unit = declare(owner, target, name).expect(name);
            assert_eq!((unit.name(), unit.target()), (name, target));
            assert_eq!(unit.edge(), None, "no edge dispatches {name}");
        }
    }

    #[test]
    fn the_kernel_declares_the_lifecycle_units_on_its_own_target() {
        let unit = declare("nest-rs-core", crate::target::LIFECYCLE, "lifecycle.hook")
            .expect("the kernel's unit");
        assert_eq!(unit.target(), crate::target::LIFECYCLE);
        assert_eq!(unit.edge(), None, "no edge dispatches a lifecycle hook");
        assert!(__private::unit_opened_by(&unit, "nest-rs-core"));
        assert!(!__private::unit_opened_by(&unit, "nest-rs-http"));
        assert!(!__private::unit_opened_by(&unit, "lifecycle"));
    }

    #[test]
    fn a_unit_no_edge_dispatches_is_declared_by_the_crate_of_its_word() {
        for (owner, target, name) in [
            ("nest-rs-testing", "nest_rs::testing", "testing.unit"),
            ("nest-rs-orm", "nest_rs::orm", "orm.seeder"),
        ] {
            let unit = declare(owner, target, name).expect(name);
            assert_eq!((unit.name(), unit.target()), (name, target));
            assert_eq!(unit.edge(), None, "no edge dispatches {name}");
            assert!(__private::unit_opened_by(&unit, owner));
            assert!(!__private::unit_opened_by(&unit, "nest-rs-core"));
        }
    }

    #[test]
    fn a_package_unit_is_opened_by_its_crate_alone() {
        let unit = declare("nestrs-kafka", "nestrs_kafka", "nestrs_kafka.message").expect("a unit");
        assert!(__private::unit_opened_by(&unit, "nestrs-kafka"));
        assert!(__private::unit_opened_by(&unit, "nestrs_kafka"));
        assert!(!__private::unit_opened_by(&unit, "nestrs-kafka-macros"));
        assert!(!__private::unit_opened_by(&unit, "nestrs-kafk"));
        assert!(!__private::unit_opened_by(&unit, "nest-rs-queue"));
    }

    /// A crate named after an edge word is still not that edge's crate.
    #[test]
    fn an_edge_unit_is_not_opened_by_a_crate_named_after_its_edge() {
        let unit = declare("nest-rs-http", "nest_rs::http", "http.request").expect("a unit");
        assert!(!__private::unit_opened_by(&unit, "http"));
    }

    #[test]
    fn a_package_unit_off_its_crate_is_refused_naming_the_fact() {
        for (owner, target, name, fact) in [
            (
                "nestrs-kafka",
                "nestrs_kafka",
                "kafka.message",
                "declared by the crate it is named after",
            ),
            (
                "queue-tools",
                "queue_tools",
                "queue.job",
                "the first word of that unit is the framework's",
            ),
            (
                "nest-rs-grpc",
                "nest_rs_grpc",
                "nest_rs_grpc.call",
                "the `nest-rs-` prefix is the framework's",
            ),
            (
                "nestrs-kafka",
                "nest_rs::kafka",
                "nestrs_kafka.message",
                "its crate's own target",
            ),
            (
                "nestrs-kafka",
                "nestrs_kafka_streams",
                "nestrs_kafka.message",
                "its crate's own target",
            ),
            (
                "nestrs-kafka",
                "nestrs_kafka",
                "lifecycle.hook",
                "the `lifecycle` units are the kernel's",
            ),
            (
                "nest-rs-http",
                "nest_rs::lifecycle",
                "lifecycle.hook",
                "the `lifecycle` units are the kernel's",
            ),
            (
                "nest-rs-core",
                "nest_rs::core",
                "lifecycle.hook",
                "`nest_rs::lifecycle`",
            ),
            (
                "nestrs-kafka",
                "nestrs_kafka",
                "testing.unit",
                "the first word of that unit is the framework's",
            ),
            (
                "nest-rs-testing",
                "nest_rs::harness",
                "testing.unit",
                "the target of its first word",
            ),
            (
                "nest-rs-orm-macros",
                "nest_rs::orm",
                "orm.seeder",
                "the crate of its first word",
            ),
            (
                "nest_rs_grpc",
                "nest_rs_grpc",
                "nest_rs_grpc.call",
                "the `nest-rs-` prefix is the framework's",
            ),
            (
                "nest-rs",
                "nest_rs::http",
                "nest_rs.request",
                "the `nest-rs-` prefix is the framework's",
            ),
            ("nestrs-s3", "nestrs_s3", "nestrs_s3.upload2", "lowercase"),
            ("nestrs-3d", "nestrs_3d", "3d.render", "lowercase"),
        ] {
            let refused = declare(owner, target, name).expect_err(name);
            assert!(
                refused.contains(fact),
                "{name} from {owner} on {target}: {refused}"
            );
        }
    }

    #[test]
    fn a_unit_off_the_grammar_is_refused_naming_the_fact() {
        for (owner, target, name, fact) in [
            ("nest-rs-queue", "nest_rs::queue", "Queue.job", "lowercase"),
            ("nest-rs-queue", "nest_rs::queue", "queue job", "lowercase"),
            ("nest-rs-queue", "nest_rs::queue", "queue", "one dot"),
            (
                "nest-rs-queue",
                "nest_rs::queue",
                "queue.job.attempt",
                "one dot",
            ),
            ("nest-rs-queue", "nest_rs::queue", ".job", "one dot"),
            ("nest-rs-queue", "nest_rs::queue", "queue.", "one dot"),
            (
                "nest-rs-grpc",
                "nest_rs::grpc",
                "grpc.call",
                "closed edge vocabulary",
            ),
            (
                "nest-rs-queue",
                "nest_rs::queu",
                "queue.job",
                "`nest_rs::<word>`",
            ),
            (
                "nest-rs-queue",
                "nest_rs::queues",
                "queue.job",
                "`nest_rs::<word>`",
            ),
            (
                "nest-rs-queue",
                "nest_rs::http",
                "queue.job",
                "`nest_rs::<word>`",
            ),
            (
                "nest-rs-redis",
                "nest_rs::queue",
                "queue.job",
                "`nest-rs-<word>`",
            ),
            (
                "nest-rs-queue-macros",
                "nest_rs::queue",
                "queue.job",
                "`nest-rs-<word>`",
            ),
            (
                "nest-rs-http",
                "nest_rs::ws",
                "ws.message",
                "`nest-rs-<word>`",
            ),
        ] {
            let refused = declare(owner, target, name).expect_err(name);
            assert!(
                refused.contains(fact),
                "{name} from {owner} on {target}: {refused}"
            );
        }
    }

    const MEASURED: crate::duration_histogram::DurationHistogram =
        crate::duration_histogram::DurationHistogram::new(
            "lifecycle.hook.duration",
            "Duration of a hook.",
            crate::duration_histogram::REQUEST_BOUNDARIES,
            &[],
        );

    #[test]
    fn a_unit_declared_with_a_duration_carries_it_and_one_without_carries_none() {
        let measured = __private::measured_unit(
            __private::declare_unit(
                "nest-rs-core",
                "nest_rs::lifecycle",
                Kind::Internal,
                "lifecycle.hook",
            ),
            &MEASURED,
        );
        assert_eq!(measured.duration(), Some(&MEASURED));
        assert_eq!(measured.name(), crate::unit::HOOK.name());
        assert_eq!(crate::unit::HOOK.duration(), None);
    }

    #[test]
    fn a_verb_reads_as_the_http_conventions_spell_it_and_no_other_does() {
        use __private::{KNOWN_VERBS, known_verb};

        for verb in KNOWN_VERBS {
            assert_eq!(known_verb(verb), Some(verb));
        }
        assert_eq!(known_verb("PURGE"), None);
        assert_eq!(known_verb("get"), None, "methods are case-sensitive");
    }
}
