//! Baseline console logging, installed at boot when no global `tracing`
//! subscriber is set; an observability stack installed in `main` first is left
//! in place. An app runs a layer of its own beside it with
//! [`install_console_with`]. [`LogSettings`] holds its configuration: settings
//! set in code, under the variables that override them field by field
//! ([`LogSettings::overlaid_by_env`]), or the variables alone
//! ([`LogSettings::from_env`]):
//!
//! - `RUST_LOG` — `EnvFilter` directives, the ecosystem's variable, default
//!   `info`, narrowed by the clamp of each library the framework wires that
//!   quotes a client's payload or a secret: a clamp never opens what the
//!   filter closes, and a directive naming such a library replaces its clamp.
//!   `<PREFIX>_LOG`, its second name before 7.0, is read by nothing: set, it is
//!   said once at `warn` naming `RUST_LOG`, once a subscriber can hear it.
//! - `<PREFIX>_LOG_FORMAT` — `text` or `json`; defaults by the declared
//!   profile (text under development and test, JSON otherwise).
//! - `<PREFIX>_LOG_SOURCE_LOCATION` — append the emitting `file:line` to each
//!   event; off by default (it leaks source paths).
//!
//! Unset or blank keeps the setting set in code, or the default; a value that
//! does not parse aborts the boot, naming the variable and never quoting the
//! value. The same variables drive the console layer of
//! `nest-rs-opentelemetry`. Behind the default `logging` cargo feature.

use std::borrow::Cow;
use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::io::{self, IsTerminal as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::field::VisitOutput;
use tracing_subscriber::filter::{LevelParseError, ParseError};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::format::{DefaultVisitor, JsonFields, Writer};
use tracing_subscriber::fmt::time::{FormatTime, SystemTime};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::{EnvFilter, Layer, Registry};

use crate::beside_console::BesideConsole;
use crate::env_prefix::EnvPrefix;
use crate::line_safe::{LineSafe, forges};
use crate::request_scope::current_correlation_with;
use crate::stderr_lines::write_stderr_line;
use crate::trace_context::{Correlation, field};

/// The tails of the framework-wide logging variables, joined with the
/// deployment's prefix by [`EnvPrefix::var`](crate::EnvPrefix::var); the
/// filter is the ecosystem's `RUST_LOG`, which takes no prefix.
///
/// `nest-rs-cli` spells them again in its templates: it links no `nest-rs-*`
/// crate.
pub mod var {
    /// `<PREFIX>_LOG_FORMAT` — `text` or `json`.
    pub const FORMAT: &str = "LOG_FORMAT";
    /// `<PREFIX>_LOG_SOURCE_LOCATION` — whether a line carries file and line.
    pub const SOURCE_LOCATION: &str = "LOG_SOURCE_LOCATION";
}

/// Shape of the console log layer's output — the grammar of
/// `<PREFIX>_LOG_FORMAT`, for every subscriber the framework ships.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LogFormat {
    /// Whatever the process declares, read as the console is built: text under
    /// a development or test profile, JSON in every other process, a deployment
    /// and an undeclared one alike. The cargo build profile has no say.
    #[default]
    ByProfile,
    /// Human-readable text.
    Text,
    /// One JSON object per event.
    Json,
}

impl LogFormat {
    /// `text`/`json`, trimmed and case-insensitive; `None` for anything else, so
    /// a caller decides whether an unrecognized value is a default or an error.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "text" => Some(Self::Text),
            "json" => Some(Self::Json),
            _ => None,
        }
    }

    /// Whether the console writes this format as JSON in this process, the
    /// question to ask of a format read back, which may hold
    /// [`ByProfile`](Self::ByProfile). The profile that reads is the one
    /// `<PREFIX>_ENV` declares, read by the configuration crate the binary
    /// links; a binary linking none runs as production.
    pub fn writes_json(self) -> bool {
        match self {
            Self::Text => false,
            Self::Json => true,
            Self::ByProfile => {
                let mut sources = inventory::iter::<ProfileSource>().peekable();
                sources.peek().is_none() || sources.any(|source| (source.deployed)())
            }
        }
    }
}

/// The filter a process logs under when `RUST_LOG` sets none.
const DEFAULT_FILTER: &str = "info";

/// The ecosystem's filter variable, the console's.
const RUST_LOG: &str = "RUST_LOG";

/// The tail of `<PREFIX>_LOG`, the filter's second name before 7.0, which
/// nothing reads: two names for one setting, one of them invented.
const RETIRED_FILTER: &str = "LOG";

/// `<PREFIX>_LOG`, when `get` sets it to anything but blank.
fn retired_filter_set(get: impl Fn(&str) -> Option<OsString>) -> Option<String> {
    let retired = EnvPrefix::var(RETIRED_FILTER);
    get(&retired)
        .is_some_and(|value| !value.to_string_lossy().trim().is_empty())
        .then_some(retired)
}

/// Whether [`say_retired_filter`] has run in this process.
static RETIRED_FILTER_SAID: AtomicBool = AtomicBool::new(false);

/// Say a set `<PREFIX>_LOG` once at `warn`, naming `RUST_LOG`, through
/// whichever subscriber the process has: a committed `.env` setting it would
/// otherwise filter nothing in silence, the cascade publishing it as a real
/// variable.
#[expect(
    clippy::disallowed_methods,
    reason = "the logging bootstrap runs before any config exists"
)]
pub(crate) fn say_retired_filter() {
    if RETIRED_FILTER_SAID.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(variable) = retired_filter_set(|name| std::env::var_os(name)) {
        tracing::warn!(
            target: crate::target::APP,
            variable = variable.as_str(),
            read_as = "RUST_LOG",
            "{}",
            crate::env_prefix::__private::RETIRED_VARIABLE,
        );
    }
}

/// The console settings every subscriber the framework ships reads:
/// `RUST_LOG`, `<PREFIX>_LOG_FORMAT` and `<PREFIX>_LOG_SOURCE_LOCATION`.
///
/// They are read from the process environment, which `#[nest_rs::main]` fills
/// with the `.env` cascade before `main` runs. Every subscriber the framework
/// ships narrows the filter by the clamps of the libraries it wires, so a
/// library that quotes a client's payload or a secret below some level writes
/// nothing below it until the filter names the library, and nothing the filter
/// closes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LogSettings {
    /// An `EnvFilter` directive, checked to parse by
    /// [`overlaid_by_env`](Self::overlaid_by_env) and
    /// [`from_env`](Self::from_env).
    pub filter: String,
    /// The console format.
    pub format: LogFormat,
    /// Whether each line carries the emitting `file:line`.
    pub source_location: bool,
}

impl Default for LogSettings {
    /// What every setting unset or blank reads as: `info`,
    /// [`LogFormat::ByProfile`], and no source location.
    fn default() -> Self {
        Self {
            filter: DEFAULT_FILTER.to_owned(),
            format: LogFormat::ByProfile,
            source_location: false,
        }
    }
}

impl LogSettings {
    /// Read and check all three; unset or blank is the default (`info`,
    /// [`LogFormat::ByProfile`], `false`), a value that does not parse is
    /// refused naming its variable.
    pub fn from_env() -> Result<Self, LogSettingsError> {
        Self::default().overlaid_by_env()
    }

    /// These settings — set in code — under the variables, field by field:
    /// each one set replaces its field, read and checked as
    /// [`from_env`](Self::from_env) reads it, and a field no variable sets
    /// keeps its value. The filter set in code is checked whatever the
    /// variables set, refused naming `LogSettings::filter`: a caller carrying
    /// it in a field of its own checks it first with
    /// [`check_filter`](Self::check_filter), naming that field.
    ///
    /// ```
    /// use nest_rs_core::logging::{LogFormat, LogSettings};
    ///
    /// let mut pinned = LogSettings::default();
    /// pinned.format = LogFormat::Json;
    /// let console = pinned.overlaid_by_env()?;
    /// # Ok::<(), nest_rs_core::logging::LogSettingsError>(())
    /// ```
    #[expect(
        clippy::disallowed_methods,
        reason = "the logging bootstrap runs before any config exists"
    )]
    pub fn overlaid_by_env(self) -> Result<Self, LogSettingsError> {
        self.overlaid_from(|name| std::env::var_os(name))
    }

    fn overlaid_from(
        self,
        get: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, LogSettingsError> {
        Self::check_filter(&self.filter, "LogSettings::filter")?;
        // `None` when unset or blank; `Some(None)` when set to a value that is
        // not UTF-8, which no setting parses.
        let set = |name: &str| match get(name)?.into_string() {
            Ok(value) if value.trim().is_empty() => None,
            Ok(value) => Some(Some(value)),
            Err(_) => Some(None),
        };

        let filter = match set(RUST_LOG) {
            Some(Some(directive)) => {
                Self::check_filter(&directive, RUST_LOG)?;
                directive
            }
            Some(None) => {
                return Err(LogSettingsError::Filter {
                    setting: RUST_LOG.to_owned(),
                    reason: "the value is not UTF-8",
                });
            }
            None => self.filter,
        };

        let format_var = EnvPrefix::var(var::FORMAT);
        let format = match set(&format_var) {
            Some(raw) => raw
                .as_deref()
                .and_then(LogFormat::parse)
                .ok_or(LogSettingsError::Format { var: format_var })?,
            None => self.format,
        };

        let location_var = EnvPrefix::var(var::SOURCE_LOCATION);
        let source_location = match set(&location_var) {
            Some(raw) => raw
                .as_deref()
                .and_then(crate::parse_bool)
                .ok_or(LogSettingsError::SourceLocation { var: location_var })?,
            None => self.source_location,
        };

        Ok(Self {
            filter,
            format,
            source_location,
        })
    }

    /// Check a directive set in code, naming `setting` — the field that
    /// carries it — in the refusal.
    pub fn check_filter(directive: &str, setting: &str) -> Result<(), LogSettingsError> {
        EnvFilter::try_new(directive)
            .map(drop)
            .map_err(|error| LogSettingsError::Filter {
                setting: setting.to_owned(),
                reason: filter_fault(&error),
            })
    }
}

/// What is wrong with a directive, said by its kind: `ParseError`'s own
/// sentence quotes a level or a field pattern it could not read.
fn filter_fault(error: &ParseError) -> &'static str {
    match std::error::Error::source(error) {
        None => {
            "a directive is malformed (each is target[span{field=value}]=level, comma-separated)"
        }
        Some(cause) if cause.is::<LevelParseError>() => {
            "a level is not one of off, error, warn, info, debug, trace"
        }
        Some(_) => "a field filter does not parse",
    }
}

/// A console setting that does not parse; it names the setting, never its
/// value.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LogSettingsError {
    /// `RUST_LOG` or a filter set in code is not an `EnvFilter` directive.
    #[error("{setting} is not a log filter: {reason}")]
    Filter {
        /// The variable or the field carrying the directive.
        setting: String,
        /// What is wrong with it, by kind.
        reason: &'static str,
    },
    /// `<PREFIX>_LOG_FORMAT` is neither `text` nor `json`.
    #[error("{var} must be `text` or `json`")]
    Format {
        /// The variable.
        var: String,
    },
    /// `<PREFIX>_LOG_SOURCE_LOCATION` is not a boolean.
    #[error("{var} must be a boolean: true/false, 1/0, yes/no or on/off")]
    SourceLocation {
        /// The variable.
        var: String,
    },
}

/// The process already has a global subscriber, so [`install_console_with`]
/// installed neither the console nor the layer given beside it.
#[derive(Debug, thiserror::Error)]
#[error(
    "a global subscriber is already installed, and is kept: neither the console nor the layer \
     beside it was installed. Call `install_console_with` first in `main`, before anything sets one"
)]
#[non_exhaustive]
pub struct DuplicateSubscriberError;

/// How many lines the console's queue holds under `#[nest_rs::main]`: a line
/// that finds it full is dropped and counted. A few hundred bytes a line keeps
/// it to single-digit MiB.
pub const CONSOLE_QUEUE_LINES: usize = 16_384;

/// How long the console's last lines may hold an exit `#[nest_rs::main]`
/// controls — the last bounded step of the way down, which
/// `SHUTDOWN_HOOKS_TIMEOUT` tabulates.
///
/// What a stdout that stopped taking lines still holds past it is lost, and
/// said in one line on stderr.
pub const CONSOLE_FLUSH_TIMEOUT: Duration = Duration::from_secs(1);

/// How often the lines the console dropped are counted aloud.
const DROP_REPORT_PERIOD: Duration = Duration::from_secs(1);

/// How long the console's writer, woken by a line, lets the lines filed after
/// it gather before writing them: a busy process pays one wake and one write a
/// batch rather than a line.
const BATCH_WINDOW: Duration = Duration::from_millis(2);

/// The bytes a written batch's buffer keeps for the next: a burst's larger one
/// is given back.
const BATCH_BYTES_KEPT: usize = 1 << 20;

/// The console's layer and text format, and the one way a subscriber becomes
/// the process's global one: the kernel's, reached by the framework's own
/// subscribers through the crate's `__private`, and installed for anyone else
/// by [`install_console`] and [`install_console_with`]. They are not API: the
/// filter and the clamps stand in front of every layer because an app composes
/// none of these itself.
pub(crate) mod __private {
    use std::cmp::Reverse;

    use tracing::level_filters::LevelFilter;
    use tracing::subscriber::Interest;
    use tracing::{Dispatch, Metadata, Subscriber, span};
    use tracing_subscriber::layer::{Context, Filter, Layer, SubscriberExt as _};
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::{EnvFilter, Registry};

    /// The console format for **text** output.
    ///
    /// A line is `timestamp level target: message fields`, then the **W3C Trace
    /// Context of the unit of work it belongs to** — `trace_id`, `span_id`, and
    /// `actor_id` once a guard resolved a principal:
    ///
    /// ```text
    /// 2026-08-18T14:49:16.529159Z DEBUG fixture::lane: creating post title="hello" trace_id=01a014ec214e7163844619af2aeaeca4 span_id=b0c095c368ba3d72
    /// ```
    ///
    /// The ids are read from the ambient context, and a line carries no span
    /// attributes or names.
    ///
    /// The builder's `with_file`, `with_line_number`, `with_timer`, `with_target`,
    /// `with_level` and `with_thread_ids` do not reach the output: `file:line` is
    /// [`source_location`](Self::new), and ANSI follows the writer.
    #[derive(Clone, Copy, Debug)]
    pub struct TextFormat {
        pub(in crate::logging) source_location: bool,
    }

    /// The console's layer, the one every subscriber the framework ships
    /// writes its lines with: [`TextFormat`] or `JsonFormat` through the
    /// `ConsoleWriter`, told of events alone.
    ///
    /// A line carries no span state, so no span reaches the `fmt` layer
    /// inside: it would format every field of a span as it opens and again at
    /// each `record` — `JsonFields` parsing the whole object back and writing
    /// it anew — for formats that never print them.
    pub struct ConsoleLayer<S>(pub(in crate::logging) Box<dyn Layer<S> + Send + Sync>);

    /// A library the framework wires whose events quote a client's payload or
    /// a secret below `level`: every subscriber the framework ships writes its
    /// events from `level` up at most — and only those the filter it was given
    /// writes — unless that filter names the library.
    ///
    /// The crate that wires the library declares it with `inventory::submit!`,
    /// beside the code that wires it, so the subscriber — which starts before
    /// any module is known — reads every clamp the binary links.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct LibraryClamp {
        pub(in crate::logging) target: &'static str,
        pub(in crate::logging) level: LevelFilter,
    }

    impl LibraryClamp {
        /// Write the events of `target` — the library's crate name, which its
        /// events' targets begin with — from `level` up.
        ///
        /// A target a directive cannot name, one whose directive would also
        /// select a target of the framework's, and a clamp at `trace`, which
        /// clamps nothing, do not compile.
        pub const fn new(target: &'static str, level: LevelFilter) -> Self {
            assert!(
                super::is_directive_target(target),
                "a clamped target is a crate name: ASCII letters, digits, `_`, `-` and `:`",
            );
            assert!(
                !super::reaches_the_framework(target),
                "a clamp never reaches the framework's own targets, which begin with `nest_rs`",
            );
            assert!(
                !matches!(level, LevelFilter::TRACE),
                "a clamp at `trace` clamps nothing",
            );
            Self { target, level }
        }
    }

    /// Whether the process runs a deployed profile, answered by the crate that
    /// reads `<PREFIX>_ENV`: the console writes text under a declared
    /// development or test profile, JSON otherwise.
    ///
    /// That crate declares it with `inventory::submit!`, so the subscriber —
    /// which starts before any config exists — asks it as it starts.
    #[derive(Clone, Copy, Debug)]
    pub struct ProfileSource {
        /// `false` under a declared development or test profile alone.
        pub deployed: fn() -> bool,
    }

    /// The filter every subscriber the framework ships applies under a
    /// directive: an event is written when the directive writes it and the
    /// [`LibraryClamp`]s let it through, so a clamp narrows the directive and
    /// never opens what it closes. Built by [`log_filter`].
    #[derive(Debug)]
    pub struct LogFilter {
        /// The directive alone.
        directive: EnvFilter,
        /// Each clamp, then the directive, whose directive naming a clamped
        /// library replaces its clamp.
        clamped: EnvFilter,
    }

    impl LogFilter {
        /// Whether both filters write `metadata` here.
        fn enabled<S>(&self, metadata: &Metadata<'_>, ctx: &Context<'_, S>) -> bool {
            self.directive.enabled(metadata, ctx.clone())
                && self.clamped.enabled(metadata, ctx.clone())
        }

        /// The most verbose level both filters can write: the stricter of
        /// their two.
        fn max_level_hint(&self) -> Option<LevelFilter> {
            match (
                self.directive.max_level_hint(),
                self.clamped.max_level_hint(),
            ) {
                (Some(directive), Some(clamped)) => Some(directive.min(clamped)),
                (hint, None) | (None, hint) => hint,
            }
        }

        fn on_new_span<S>(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
            self.directive.on_new_span(attrs, id, ctx.clone());
            self.clamped.on_new_span(attrs, id, ctx);
        }

        fn on_record<S>(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
            self.directive.on_record(id, values, ctx.clone());
            self.clamped.on_record(id, values, ctx);
        }

        fn on_enter<S>(&self, id: &span::Id, ctx: Context<'_, S>) {
            self.directive.on_enter(id, ctx.clone());
            self.clamped.on_enter(id, ctx);
        }

        fn on_exit<S>(&self, id: &span::Id, ctx: Context<'_, S>) {
            self.directive.on_exit(id, ctx.clone());
            self.clamped.on_exit(id, ctx);
        }

        fn on_close<S>(&self, id: span::Id, ctx: Context<'_, S>) {
            self.directive.on_close(id.clone(), ctx.clone());
            self.clamped.on_close(id, ctx);
        }
    }

    /// What two filters that must both agree say of a callsite.
    fn both(directive: Interest, clamped: Interest) -> Interest {
        if directive.is_never() || clamped.is_never() {
            Interest::never()
        } else if directive.is_always() && clamped.is_always() {
            Interest::always()
        } else {
            Interest::sometimes()
        }
    }

    impl<S: Subscriber> Layer<S> for LogFilter {
        fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
            both(
                Layer::<S>::register_callsite(&self.directive, metadata),
                Layer::<S>::register_callsite(&self.clamped, metadata),
            )
        }

        fn max_level_hint(&self) -> Option<LevelFilter> {
            self.max_level_hint()
        }

        fn enabled(&self, metadata: &Metadata<'_>, ctx: Context<'_, S>) -> bool {
            self.enabled(metadata, &ctx)
        }

        fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
            self.on_new_span(attrs, id, ctx);
        }

        fn on_record(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
            self.on_record(id, values, ctx);
        }

        fn on_enter(&self, id: &span::Id, ctx: Context<'_, S>) {
            self.on_enter(id, ctx);
        }

        fn on_exit(&self, id: &span::Id, ctx: Context<'_, S>) {
            self.on_exit(id, ctx);
        }

        fn on_close(&self, id: span::Id, ctx: Context<'_, S>) {
            self.on_close(id, ctx);
        }
    }

    /// The same filter on one layer: the OTLP log appender's.
    impl<S> Filter<S> for LogFilter {
        fn enabled(&self, metadata: &Metadata<'_>, ctx: &Context<'_, S>) -> bool {
            self.enabled(metadata, ctx)
        }

        fn callsite_enabled(&self, metadata: &'static Metadata<'static>) -> Interest {
            both(
                Filter::<S>::callsite_enabled(&self.directive, metadata),
                Filter::<S>::callsite_enabled(&self.clamped, metadata),
            )
        }

        fn max_level_hint(&self) -> Option<LevelFilter> {
            self.max_level_hint()
        }

        fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
            self.on_new_span(attrs, id, ctx);
        }

        fn on_record(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
            self.on_record(id, values, ctx);
        }

        fn on_enter(&self, id: &span::Id, ctx: Context<'_, S>) {
            self.on_enter(id, ctx);
        }

        fn on_exit(&self, id: &span::Id, ctx: Context<'_, S>) {
            self.on_exit(id, ctx);
        }

        fn on_close(&self, id: span::Id, ctx: Context<'_, S>) {
            self.on_close(id, ctx);
        }
    }

    /// The filter every subscriber the framework ships applies under
    /// `directive`: `directive`, narrowed by each [`LibraryClamp`] the binary
    /// links.
    pub fn log_filter(directive: &str) -> LogFilter {
        let mut clamps: Vec<&LibraryClamp> = inventory::iter::<LibraryClamp>().collect();
        // Of one target's clamps the stricter comes last, which `EnvFilter` keeps.
        clamps.sort_by_key(|clamp| (clamp.target, Reverse(clamp.level)));
        let mut clamped: String = clamps
            .iter()
            .map(|clamp| format!("{}={},", clamp.target, clamp.level))
            .collect();
        clamped.push_str(directive);
        LogFilter {
            directive: EnvFilter::new(directive),
            clamped: EnvFilter::new(clamped),
        }
    }

    /// A subscriber that writes nothing and filters as [`log_filter`] does
    /// under `directive`: what a test asks `tracing::event_enabled!` through.
    pub fn filter_dispatch(directive: &str) -> Dispatch {
        Dispatch::new(Registry::default().with(log_filter(directive)))
    }

    /// Install `subscriber` as the process's global one and bridge `log`
    /// records into it: `false` when the process already has a global
    /// subscriber, which is kept. A `log` logger set before keeps the `log`
    /// records, said once at `warn` through the subscriber just installed, as
    /// a set `<PREFIX>_LOG` is. A line filed while `subscriber` writes another
    /// reaches it too.
    pub fn install_global_subscriber<S>(subscriber: S) -> bool
    where
        S: Subscriber + Send + Sync + 'static,
    {
        let tried = Dispatch::new(crate::fenced::Fenced::new(subscriber)).try_init();
        if tried.as_ref().is_err_and(is_already_set) {
            // Making the refused one raised the process's level to its own.
            tracing::callsite::rebuild_interest_cache();
            crate::panic::hold_dispatch_reentrance();
            return false;
        }
        crate::fenced::mark_installed();
        if let Err(error) = tried {
            tracing::warn!(
                target: crate::target::APP,
                error = %crate::error_message(&error),
                "a `log` logger was already set: `log` records keep it, and only `tracing` \
                 events reach the subscriber installed",
            );
        }
        super::say_retired_filter();
        true
    }

    /// Whether `refused` is the subscriber's refusal, where the process already
    /// had one, and not the `log` bridge's, which `try_init` sets after it and
    /// says in the same type: the process has a subscriber either way, so one
    /// more is refused in the subscriber's own words. The refused subscriber
    /// still being alive says nothing: another thread registering a callsite
    /// holds it a moment longer.
    fn is_already_set(refused: &tracing_subscriber::util::TryInitError) -> bool {
        tracing::dispatcher::set_global_default(Dispatch::none())
            .is_err_and(|already| already.to_string() == refused.to_string())
    }

    /// The field `tracing-log` keeps a `log` record's own target in.
    pub const BRIDGED_TARGET: &str = "log.target";

    /// Whether an event under `target` and `name` is one `tracing-log` files a
    /// record of the `log` crate as, its own target in [`BRIDGED_TARGET`].
    pub fn is_bridged(target: &str, name: &str) -> bool {
        target == "log" && name == "log event"
    }
}

use __private::{
    BRIDGED_TARGET, ConsoleLayer, LibraryClamp, ProfileSource, TextFormat, is_bridged, log_filter,
};

inventory::collect!(LibraryClamp);

inventory::collect!(ProfileSource);

/// Whether every subscriber the framework ships writes, under the filter
/// `$directive`, an event on `$target` at `$level` — a `tracing::Level`
/// constant's name: what a crate clamping a library tests its clamp through.
#[doc(hidden)]
#[macro_export]
macro_rules! __written_under {
    ($directive:expr, $target:expr, $level:ident) => {
        $crate::tracing::dispatcher::with_default(
            &$crate::__private::filter_dispatch($directive),
            || $crate::tracing::event_enabled!(target: $target, $crate::tracing::Level::$level),
        )
    };
}

/// What every target of the framework's begins with.
const FRAMEWORK_ROOT: &str = "nest_rs";

/// Whether `target` is one a directive names whole: ASCII letters, digits,
/// `_`, `-` and `:`, at least one.
const fn is_directive_target(target: &str) -> bool {
    let bytes = target.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':')) {
            return false;
        }
        at += 1;
    }
    !bytes.is_empty()
}

/// Whether a directive naming `target` selects a target of the framework's:
/// `EnvFilter` matches with `starts_with` on the raw string, both ways round
/// here since either may be the longer.
const fn reaches_the_framework(target: &str) -> bool {
    let (target, root) = (target.as_bytes(), FRAMEWORK_ROOT.as_bytes());
    let shared = if target.len() < root.len() {
        target.len()
    } else {
        root.len()
    };
    crate::operation_log::eq_bytes(target, 0, root, 0, shared)
}

/// The process's console queue, opened on first use; `None` writes stdout
/// directly.
static CONSOLE: OnceLock<Option<Arc<Queue>>> = OnceLock::new();

/// The process's console, the writer every subscriber the framework ships
/// writes its lines through.
///
/// Under `#[nest_rs::main]` it is stdout written in batches by one thread
/// of its own (`nestrs-log`) through a queue of [`CONSOLE_QUEUE_LINES`]: a
/// line that finds the queue full — a stdout nobody drains — is dropped and
/// counted, never waited for, so no task stalls on the console. Once a second,
/// while lines were dropped, one `warn` on [`APP`](crate::target::APP) says
/// how many since the process started (`dropped`), and every exit
/// `#[nest_rs::main]` controls waits until each line queued before it is
/// written, within [`CONSOLE_FLUSH_TIMEOUT`]. Elsewhere — a test binary, a
/// process that runs an `App` without it — it is stdout, written
/// synchronously, so nothing queued is lost at an exit the kernel does not
/// see.
#[derive(Clone)]
struct ConsoleWriter(Option<&'static Queue>);

impl ConsoleWriter {
    /// The process's writer; under `#[nest_rs::main]` its queue and its
    /// thread start on first use.
    fn get() -> Self {
        Self(CONSOLE.get_or_init(open).as_deref())
    }

    fn queued(&self) -> bool {
        self.0.is_some()
    }
}

impl fmt::Debug for ConsoleWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mode = if self.queued() { "queued" } else { "direct" };
        f.debug_tuple("ConsoleWriter").field(&mode).finish()
    }
}

impl<'a> MakeWriter<'a> for ConsoleWriter {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

impl io::Write for ConsoleWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.0 {
            Some(queue) => {
                queue.push(buf);
                Ok(buf.len())
            }
            None => io::stdout().write(buf),
        }
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        match self.0 {
            Some(queue) => {
                queue.push(buf);
                Ok(())
            }
            None => io::stdout().write_all(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.0 {
            Some(_) => Ok(()),
            None => io::stdout().flush(),
        }
    }
}

/// The console's queue under `#[nest_rs::main]`, shared by every line filed,
/// its writer thread and the exits waiting on it.
struct Queue {
    state: Mutex<Queued>,
    /// Wakes the writer waiting on an empty queue, or gathering a batch an
    /// exit waits for.
    arrived: Condvar,
    /// Wakes an exit waiting on the writer.
    wrote: Condvar,
    capacity: usize,
    /// How long a batch gathers once its first line woke the writer.
    window: Duration,
}

/// Lines end to end, as the writer writes them: in one call.
#[derive(Default)]
struct Batch {
    bytes: Vec<u8>,
    /// Where each line ends in `bytes`.
    ends: Vec<usize>,
}

impl Batch {
    fn len(&self) -> usize {
        self.ends.len()
    }

    fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    fn push(&mut self, line: &[u8]) {
        self.bytes.extend_from_slice(line);
        self.ends.push(self.bytes.len());
    }

    /// Write every line to `out`; past a refusal, how many lines it did not
    /// take whole.
    fn write_to(&self, out: &mut impl io::Write) -> Result<(), (usize, io::Error)> {
        let mut written = 0;
        while written < self.bytes.len() {
            match out.write(&self.bytes[written..]) {
                Ok(0) => return Err((self.left_after(written), io::ErrorKind::WriteZero.into())),
                Ok(taken) => written += taken,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err((self.left_after(written), error)),
            }
        }
        Ok(())
    }

    /// How many lines end past the first `written` bytes.
    fn left_after(&self, written: usize) -> usize {
        self.len() - self.ends.partition_point(|&end| end <= written)
    }

    /// Empty it for the next batch, giving back what a burst grew it to.
    fn clear(&mut self) {
        self.bytes.clear();
        self.ends.clear();
        self.bytes.shrink_to(BATCH_BYTES_KEPT);
    }
}

/// What the queue holds and how far the writer got, under one lock, so an exit
/// waits for exactly the lines queued before it.
#[derive(Default)]
struct Queued {
    lines: Batch,
    /// Every line the queue took.
    taken: u64,
    /// Every line the writer is done with, written or refused.
    done: u64,
    /// Every line dropped: by a full queue, or refused by stdout.
    dropped: u64,
    /// Whether the writer waits for a line.
    writer_idle: bool,
    /// How many exits wait on the writer.
    exits_waiting: usize,
}

impl Queue {
    fn new(capacity: usize, window: Duration) -> Self {
        Self {
            state: Mutex::default(),
            arrived: Condvar::new(),
            wrote: Condvar::new(),
            capacity,
            window,
        }
    }

    fn state(&self) -> MutexGuard<'_, Queued> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queue `line`, or drop and count it when the queue is full: it never
    /// waits on stdout.
    fn push(&self, line: &[u8]) {
        let mut state = self.state();
        if state.lines.len() >= self.capacity {
            state.dropped += 1;
            return;
        }
        state.lines.push(line);
        state.taken += 1;
        let wake = std::mem::take(&mut state.writer_idle);
        drop(state);
        if wake {
            self.arrived.notify_one();
        }
    }

    /// Move every queued line into the empty `batch`. On an empty queue, wait
    /// for a line — at most `idle` when given —, then let the lines after it
    /// gather for the queue's window, unless an exit waits for them.
    fn take(&self, batch: &mut Batch, idle: Option<Duration>) {
        let mut state = self.state();
        if state.lines.is_empty() && idle != Some(Duration::ZERO) {
            state.writer_idle = true;
            state = match idle {
                Some(idle) => {
                    self.arrived
                        .wait_timeout(state, idle)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self
                    .arrived
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
            };
            state.writer_idle = false;
            let gathered = Instant::now() + self.window;
            while !state.lines.is_empty() && state.exits_waiting == 0 {
                let left = gathered.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                state = self
                    .arrived
                    .wait_timeout(state, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
        std::mem::swap(&mut state.lines, batch);
    }

    /// Count the `done` lines the writer handled, `refused` of them by stdout,
    /// for the exits waiting on them. Returns the lines dropped so far.
    fn settle(&self, done: u64, refused: u64) -> u64 {
        let mut state = self.state();
        state.done += done;
        state.dropped += refused;
        if done > 0 && state.exits_waiting > 0 {
            self.wrote.notify_all();
        }
        state.dropped
    }

    /// The writer thread: write every queued batch to `out`, in order, and once
    /// a period, while lines were dropped, file how many. The first line `out`
    /// refuses is also said on stderr, since the count travels on `out`.
    fn write_out(&self, mut out: impl io::Write) {
        let mut batch = Batch::default();
        let (mut dropped, mut said) = (0, 0);
        let mut refusal_said = false;
        let mut report_at = Instant::now() + DROP_REPORT_PERIOD;
        loop {
            let idle =
                (dropped > said).then(|| report_at.saturating_duration_since(Instant::now()));
            self.take(&mut batch, idle);
            let refused = batch
                .write_to(&mut out)
                .err()
                .map_or(0, |(refused, error)| {
                    if !refusal_said {
                        refusal_said = true;
                        write_stderr_line(format_args!(
                            "nestrs: stdout refused a console line, so each it refuses is dropped \
                         and counted: {}",
                            LineSafe(&crate::error_message(&error))
                        ));
                    }
                    refused
                });
            dropped = self.settle(batch.len() as u64, refused as u64);
            batch.clear();
            if Instant::now() >= report_at {
                report_at = Instant::now() + DROP_REPORT_PERIOD;
                if dropped > said {
                    said = dropped;
                    tracing::warn!(
                        target: crate::target::APP,
                        dropped,
                        "log lines dropped while the console was stalled",
                    );
                }
            }
        }
    }

    /// Wait until the writer is done with every line queued before this call,
    /// at most `bound`; whether it was.
    fn written_within(&self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        let mut state = self.state();
        let queued = state.taken;
        state.exits_waiting += 1;
        // A batch still gathering is written at once.
        self.arrived.notify_one();
        let written = loop {
            if state.done >= queued {
                break true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break false;
            }
            state = self
                .wrote
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        };
        state.exits_waiting -= 1;
        written
    }
}

fn open() -> Option<Arc<Queue>> {
    if !crate::way_down::under_main() {
        return None;
    }
    started(
        |writer| {
            std::thread::Builder::new()
                .name("nestrs-log".to_owned())
                .spawn(move || writer.write_out(io::stdout()))
                .map(drop)
        },
        write_stderr_line,
    )
}

/// The console's queue, once `spawn` started the thread writing it out; or
/// `None` — stdout written directly — when it could not, which `say` reports.
fn started(
    spawn: impl FnOnce(Arc<Queue>) -> io::Result<()>,
    say: impl FnOnce(fmt::Arguments<'_>),
) -> Option<Arc<Queue>> {
    let queue = Arc::new(Queue::new(CONSOLE_QUEUE_LINES, BATCH_WINDOW));
    match spawn(Arc::clone(&queue)) {
        Ok(()) => Some(queue),
        Err(error) => {
            say(format_args!(
                "nestrs: the console queue could not start, so stdout is written directly: {}",
                LineSafe(&crate::error_message(&error))
            ));
            None
        }
    }
}

/// Wait until every line the console queued so far is written, at most
/// [`CONSOLE_FLUSH_TIMEOUT`]: the exits `#[nest_rs::main]` controls call it
/// last, and a line filed after it is not waited for. A line about the console
/// itself goes to stderr, which its queue never holds.
pub(crate) fn flush_console() {
    let Some(queue) = CONSOLE.get().and_then(Option::as_deref) else {
        return;
    };
    if !queue.written_within(CONSOLE_FLUSH_TIMEOUT) {
        write_stderr_line(format_args!(
            "nestrs: the console's last lines were abandoned after {} ms: stdout stopped taking them",
            CONSOLE_FLUSH_TIMEOUT.as_millis()
        ));
    }
}

/// SGR sequences spelled out: tracing-subscriber's own `Style` is private.
const ANSI_RESET: &str = "\x1b[0m";
const ANSI_DIM: &str = "\x1b[2m";

/// The colour and five-column label `Format<Full>` gives each level, byte for
/// byte.
fn level_style(level: &Level) -> (&'static str, &'static str) {
    match *level {
        Level::TRACE => ("\x1b[35m", "TRACE"),
        Level::DEBUG => ("\x1b[34m", "DEBUG"),
        Level::INFO => ("\x1b[32m", " INFO"),
        Level::WARN => ("\x1b[33m", " WARN"),
        Level::ERROR => ("\x1b[31m", "ERROR"),
    }
}

/// An unreadable clock writes a placeholder rather than failing the line, as
/// `Format<Full>` does.
fn write_timestamp(writer: &mut Writer<'_>) -> fmt::Result {
    if SystemTime.format_time(writer).is_err() {
        writer.write_str("<unknown time>")?;
    }
    Ok(())
}

fn dimmed(
    writer: &mut Writer<'_>,
    ansi: bool,
    body: impl FnOnce(&mut Writer<'_>) -> fmt::Result,
) -> fmt::Result {
    if ansi {
        writer.write_str(ANSI_DIM)?;
        body(writer)?;
        writer.write_str(ANSI_RESET)
    } else {
        body(writer)
    }
}

/// Run `write` against the current correlation, borrowed: `current_actor_id`
/// would allocate a `String` per event.
fn with_current_correlation(write: impl FnOnce(&Correlation) -> fmt::Result) -> fmt::Result {
    current_correlation_with(write).unwrap_or(Ok(()))
}

/// Render an event's own fields, `duration_ms` padded to
/// [`DURATION_DECIMALS`](crate::operation_log::DURATION_DECIMALS) so it reads as
/// a column; JSON does not pad.
fn write_event_fields(writer: &mut Writer<'_>, event: &Event<'_>) -> fmt::Result {
    let mut visitor = FixedWidthDurations(DefaultVisitor::new(writer.by_ref(), true));
    event.record(&mut visitor);
    visitor.0.finish()
}

struct FixedWidthDurations<'a>(DefaultVisitor<'a>);

impl Visit for FixedWidthDurations<'_> {
    fn record_f64(&mut self, field: &Field, value: f64) {
        if field.name() == crate::operation_log::DURATION_MS {
            let decimals = crate::operation_log::DURATION_DECIMALS;
            // `Arguments` debug-prints as it displays, so no quotes are added.
            self.0
                .record_debug(field, &format_args!("{value:.decimals$}"));
        } else {
            self.0.record_f64(field, value);
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        // `DefaultVisitor` writes the message bare, bypassing `record_debug`.
        if field.name() == "message" {
            self.0
                .record_debug(field, &format_args!("{}", LineSafe(&value)));
        } else {
            self.0.record_str(field, value);
        }
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        let message = crate::error_message(value);
        self.0
            .record_debug(field, &format_args!("{}", LineSafe(&message)));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.record_debug(field, &LineSafe(&value));
    }
}

impl TextFormat {
    /// `source_location` appends the emitting `file:line`, as
    /// `<PREFIX>_LOG_SOURCE_LOCATION` does.
    pub fn new(source_location: bool) -> Self {
        Self { source_location }
    }
}

impl<S, N> FormatEvent<S, N> for TextFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let ansi = writer.has_ansi_escapes();
        let source = EventSource::of(event, self.source_location);

        dimmed(&mut writer, ansi, write_timestamp)?;
        writer.write_char(' ')?;

        let (colour, label) = level_style(event.metadata().level());
        if ansi {
            writer.write_str(colour)?;
            writer.write_str(label)?;
            writer.write_str(ANSI_RESET)?;
        } else {
            writer.write_str(label)?;
        }
        writer.write_char(' ')?;

        dimmed(&mut writer, ansi, |writer| {
            writer.write_str(&source.target)?;
            writer.write_char(':')
        })?;
        writer.write_char(' ')?;

        if self.source_location && (source.file.is_some() || source.line.is_some()) {
            dimmed(&mut writer, ansi, |writer| source.write_location(writer))?;
            writer.write_char(' ')?;
        }

        write_event_fields(&mut writer, event)?;

        with_current_correlation(|correlation| {
            write!(
                writer,
                " {}={} {}={}",
                field::TRACE_ID,
                correlation.trace_id(),
                field::SPAN_ID,
                correlation.span_id()
            )?;
            if let Some(actor_id) = correlation.actor_id() {
                writer.write_str(" ")?;
                writer.write_str(field::ACTOR_ID)?;
                writer.write_char('=')?;
                write_text_value(&mut writer, actor_id)?;
            }
            Ok(())
        })?;
        writer.write_char('\n')
    }
}

/// `value` bare when it is only ASCII alphanumerics and `-_.@:/+`, debug-quoted
/// otherwise: an `actor_id` can come off the wire (CWE-117).
fn write_text_value(writer: &mut Writer<'_>, value: &str) -> fmt::Result {
    let bare = !value.is_empty()
        && value.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '@' | ':' | '/' | '+')
        });
    if bare {
        writer.write_str(value)
    } else {
        write!(writer, "{value:?}")
    }
}

/// The console format for **JSON** output — [`TextFormat`]'s rule, serialized.
///
/// `trace_id`, `span_id`, `trace_flags` and `actor_id` are top-level keys; the
/// others are `tracing-subscriber`'s own — `timestamp`, `level`, `fields`,
/// `target`, `filename`, `line_number`.
#[derive(Clone, Copy, Debug)]
struct JsonFormat {
    source_location: bool,
}

impl JsonFormat {
    /// `source_location` adds the emitting `filename` and `line_number`, as
    /// `<PREFIX>_LOG_SOURCE_LOCATION` does.
    fn new(source_location: bool) -> Self {
        Self { source_location }
    }
}

/// Bound to [`JsonFields`] so a layer pairing this format with the plain-text
/// field formatter is a compile error.
impl<S> FormatEvent<S, JsonFields> for JsonFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn format_event(
        &self,
        _ctx: &FmtContext<'_, S, JsonFields>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let source = EventSource::of(event, self.source_location);

        writer.write_str("{\"timestamp\":\"")?;
        write_timestamp(&mut writer)?;
        writer.write_str("\",\"level\":\"")?;
        writer.write_str(event.metadata().level().as_str())?;
        writer.write_str("\",\"fields\":")?;
        write_json_fields(&mut writer, event)?;

        writer.write_str(",\"target\":\"")?;
        write_json_escaped(&mut writer, &source.target)?;
        writer.write_char('"')?;

        if self.source_location {
            if let Some(file) = &source.file {
                writer.write_str(",\"filename\":\"")?;
                write_json_escaped(&mut writer, file)?;
                writer.write_char('"')?;
            }
            if let Some(line) = source.line {
                write!(writer, ",\"line_number\":{line}")?;
            }
        }

        with_current_correlation(|correlation| {
            write!(
                writer,
                ",\"{}\":\"{}\",\"{}\":\"{}\",\"{}\":\"{}\"",
                field::TRACE_ID,
                correlation.trace_id(),
                field::SPAN_ID,
                correlation.span_id(),
                field::TRACE_FLAGS,
                correlation.flags()
            )?;
            if let Some(actor_id) = correlation.actor_id() {
                writer.write_str(",\"")?;
                writer.write_str(field::ACTOR_ID)?;
                writer.write_str("\":\"")?;
                write_json_escaped(&mut writer, actor_id)?;
                writer.write_char('"')?;
            }
            Ok(())
        })?;
        writer.write_str("}\n")
    }
}

/// Render an event's own fields as one JSON object in [`JsonFields`]' shape,
/// written here because its visitor has no `record_error` and drops the chain.
fn write_json_fields(writer: &mut Writer<'_>, event: &Event<'_>) -> fmt::Result {
    let mut visitor = JsonFieldWriter {
        writer: writer.by_ref(),
        fields: event.metadata().fields(),
        first: true,
        result: Ok(()),
    };
    visitor.writer.write_char('{')?;
    event.record(&mut visitor);
    visitor.result?;
    writer.write_char('}')
}

struct JsonFieldWriter<'w> {
    writer: Writer<'w>,
    fields: &'static tracing::field::FieldSet,
    first: bool,
    result: fmt::Result,
}

impl JsonFieldWriter<'_> {
    /// Not after an error, and not when a later field carries the same name, so
    /// the last value wins without buffering.
    fn writes(&self, field: &Field) -> bool {
        self.result.is_ok()
            && !self
                .fields
                .iter()
                .any(|other| other.name() == field.name() && other.index() > field.index())
    }

    fn key(&mut self, field: &Field) -> fmt::Result {
        if !std::mem::take(&mut self.first) {
            self.writer.write_char(',')?;
        }
        self.writer.write_char('"')?;
        write_json_escaped(&mut self.writer, field.name())?;
        self.writer.write_str("\":")
    }

    fn raw(&mut self, field: &Field, value: impl fmt::Display) {
        if !self.writes(field) {
            return;
        }
        self.result = self
            .key(field)
            .and_then(|()| write!(self.writer, "{value}"));
    }

    fn string(&mut self, field: &Field, value: impl fmt::Display) {
        if !self.writes(field) {
            return;
        }
        self.result = self.key(field).and_then(|()| {
            self.writer.write_char('"')?;
            write!(JsonEscaping(&mut self.writer), "{value}")?;
            self.writer.write_char('"')
        });
    }

    /// A JSON number where an `i64` holds it, else its digits as a string: how the
    /// log bridge types the exported record's.
    fn integer<I>(&mut self, field: &Field, value: I)
    where
        I: fmt::Display + Copy,
        i64: TryFrom<I>,
    {
        match i64::try_from(value) {
            Ok(held) => self.raw(field, held),
            Err(_) => self.string(field, value),
        }
    }
}

impl Visit for JsonFieldWriter<'_> {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.raw(field, value);
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.integer(field, value);
    }

    fn record_i128(&mut self, field: &Field, value: i128) {
        self.integer(field, value);
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.integer(field, value);
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.raw(field, value);
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if value.is_finite() {
            // `Debug` keeps a whole float's `.0`, so a backend types it a float.
            self.raw(field, format_args!("{value:?}"));
        } else {
            self.raw(field, "null");
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.string(field, value);
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.string(field, crate::error_message(value));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.string(field, format_args!("{value:?}"));
    }
}

struct JsonEscaping<'a, 'w>(&'a mut Writer<'w>);

impl fmt::Write for JsonEscaping<'_, '_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        write_json_escaped(self.0, text)
    }
}

/// The JSON string-body escapes, plus every character [`LineSafe`] escapes, as
/// `\uXXXX`. Not `serde_json`: it allocates per value or wants an `io::Write`.
fn write_json_escaped(writer: &mut Writer<'_>, value: &str) -> fmt::Result {
    fn escape(ch: char) -> Option<&'static str> {
        match ch {
            '"' => Some("\\\""),
            '\\' => Some("\\\\"),
            '\n' => Some("\\n"),
            '\r' => Some("\\r"),
            '\t' => Some("\\t"),
            _ => None,
        }
    }

    let mut run = 0;
    for (at, ch) in value.char_indices() {
        if let Some(escaped) = escape(ch) {
            writer.write_str(&value[run..at])?;
            writer.write_str(escaped)?;
            run = at + ch.len_utf8();
        } else if forges(ch) {
            writer.write_str(&value[run..at])?;
            write!(writer, "\\u{:04x}", ch as u32)?;
            run = at + ch.len_utf8();
        }
    }
    writer.write_str(&value[run..])
}

/// Where an event says it came from — its own metadata, or, for an event that
/// arrived through the `log` bridge, the record's `log.*` fields.
///
/// This replaces `tracing_log::NormalizeEvent`, whose crate fails the
/// freshness rule of `manifests-ci.md`.
pub(crate) struct EventSource {
    pub(crate) target: Cow<'static, str>,
    file: Option<Cow<'static, str>>,
    line: Option<u32>,
    /// Off skips allocating a bridged event's `log.file` nobody prints.
    want_location: bool,
}

impl EventSource {
    pub(crate) fn of(event: &Event<'_>, source_location: bool) -> Self {
        let meta = event.metadata();
        let mut source = Self {
            target: Cow::Borrowed(meta.target()),
            file: meta.file().map(Cow::Borrowed),
            line: meta.line(),
            want_location: source_location,
        };
        if is_bridged(meta.target(), meta.name()) {
            event.record(&mut source);
        }
        source
    }

    /// `file:line:`, each half written only if the source knew it.
    fn write_location(&self, writer: &mut Writer<'_>) -> fmt::Result {
        if let Some(file) = &self.file {
            writer.write_str(file)?;
            writer.write_char(':')?;
        }
        if let Some(line) = self.line {
            write!(writer, "{line}:")?;
        }
        Ok(())
    }
}

impl Visit for EventSource {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            BRIDGED_TARGET => self.target = Cow::Owned(value.to_owned()),
            "log.file" if self.want_location => {
                self.file = Some(Cow::Owned(value.to_owned()));
            }
            _ => {}
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "log.line" {
            self.line = u32::try_from(value).ok();
        }
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn fmt::Debug) {}
}

/// Install the fallback console subscriber unless one is already set, then
/// say a set `<PREFIX>_LOG` through whichever subscriber the process has.
pub(crate) fn init_fallback() -> Result<()> {
    if !crate::process_start::subscriber_set() {
        install_console(&LogSettings::from_env()?);
    }
    say_retired_filter();
    Ok(())
}

/// Install the kernel's console subscriber as the process's global one, as
/// `settings` describe it — their filter, their format and their source
/// location — writing through the process's console: the subscriber an `App`
/// installs when `main` installed none, for a binary that runs no `App` (a
/// migration runner, a seed).
///
/// `false` when the process already has a global subscriber, which is kept.
/// `log` records reach the console too, unless a `log` logger was set before,
/// which keeps them: the console then says so once, at `warn`. An app putting a
/// layer of its own beside it calls [`install_console_with`].
///
/// ```no_run
/// use nest_rs_core::logging::{LogSettings, install_console};
///
/// #[nest_rs_core::main]
/// async fn main() -> anyhow::Result<()> {
///     install_console(&LogSettings::from_env()?);
///     tracing::info!("migrating");
///     Ok(())
/// }
/// ```
pub fn install_console(settings: &LogSettings) -> bool {
    let installed = __private::install_global_subscriber(console(settings));
    if installed {
        KERNEL_CONSOLE.store(true, Ordering::Relaxed);
    }
    installed
}

/// Install the kernel's console as [`install_console`] does, with `layer`, a
/// `tracing-subscriber` layer of the app's own, beside it: what hands an event
/// to something besides the console, an error tracker, a file or a counter.
///
/// `layer` is told each event the console writes, once it has, and nothing
/// else:
///
/// - **What the console withholds never reaches it.** The settings' filter and
///   the framework's clamps on the libraries that quote a payload stand in
///   front of it whatever filter it carries, and an error value reads as
///   [`error_message`](fn@crate::error_message) says it.
/// - **It is told of no span**, whose fields hold what a client addressed. The
///   unit an event belongs to is read through
///   [`current_trace_id`](crate::current_trace_id),
///   [`current_span_id`](crate::current_span_id) and
///   [`current_actor_id`](crate::current_actor_id).
/// - **What it refuses, it alone does not hear.** It refuses through
///   `with_filter` or its `enabled`, and its filter through its own `enabled`:
///   neither's `event_enabled` is read, nor what a callsite is answered.
///
/// Any other value reaches it as it was filed, unescaped, and so do the event's
/// file and line. A record of the `log` crate reaches it under the target
/// `log`, its own in the field `log.target`, by which a filter judges it. It
/// hears the events it files itself: a layer filing one for every event it
/// hears never stops.
///
/// It runs on the thread that files the event, which may stand outside the
/// runtime, and must not panic there: a panic is said on stderr and ends in the
/// layer, but one raised while a panic hook files its line aborts the process.
///
/// One layer goes in. Several joined with `and_then`, one of which files events
/// or opens spans while it is told, may disturb the others' filters, which is
/// tracing-subscriber's own behaviour.
///
/// Call it first in `main`, since a process has one subscriber: an `App` built
/// afterwards keeps it, and `OpenTelemetry::init`, which installs its own, is
/// refused. Whether `layer` exports is the app's to know, so
/// [`App::run`](crate::App::run) refuses no OTLP endpoint beside it.
///
/// # Errors
///
/// [`DuplicateSubscriberError`] when the process already has a global
/// subscriber, which is kept.
///
/// ```no_run
/// use std::sync::Arc;
/// use std::sync::atomic::{AtomicU64, Ordering};
///
/// use nest_rs_core::logging::{LogSettings, install_console_with};
/// use tracing::{Event, Level, Subscriber};
/// use tracing_subscriber::Layer;
/// use tracing_subscriber::layer::Context;
///
/// #[derive(Clone, Default)]
/// struct ErrorCount(Arc<AtomicU64>);
///
/// impl<S: Subscriber> Layer<S> for ErrorCount {
///     fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
///         if *event.metadata().level() == Level::ERROR {
///             self.0.fetch_add(1, Ordering::Relaxed);
///         }
///     }
/// }
///
/// #[nest_rs_core::main]
/// async fn main() -> anyhow::Result<()> {
///     let errors = ErrorCount::default();
///     install_console_with(&LogSettings::from_env()?, errors.clone())?;
///     tracing::error!("a row was refused");
///     tracing::info!(errors = errors.0.load(Ordering::Relaxed), "import over");
///     Ok(())
/// }
/// ```
pub fn install_console_with(
    settings: &LogSettings,
    layer: impl Layer<Registry> + Send + Sync + 'static,
) -> Result<(), DuplicateSubscriberError> {
    // Not `KERNEL_CONSOLE`: whether the layer exports is the app's to know.
    if __private::install_global_subscriber(console_with(settings, layer)) {
        Ok(())
    } else {
        Err(DuplicateSubscriberError)
    }
}

/// The kernel's console subscriber with `layer` beside it.
fn console_with(
    settings: &LogSettings,
    layer: impl Layer<Registry> + Send + Sync + 'static,
) -> impl Subscriber + Send + Sync + 'static {
    console(settings).with(BesideConsole::new(layer))
}

/// Whether [`install_console`] made the kernel's console the process's global
/// subscriber, which exports nothing.
static KERNEL_CONSOLE: AtomicBool = AtomicBool::new(false);

/// Whether the process logs through the kernel's console alone — the one
/// subscriber of which the kernel knows that nothing is exported.
pub(crate) fn kernel_console_installed() -> bool {
    KERNEL_CONSOLE.load(Ordering::Relaxed)
}

/// The kernel's console subscriber, as `settings` describe it.
fn console(settings: &LogSettings) -> impl Subscriber + Send + Sync + 'static {
    Registry::default()
        .with(log_filter(&settings.filter))
        .with(ConsoleLayer::new(settings.format, settings.source_location))
}

impl<S> ConsoleLayer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    /// The console's layer writing `format`, each line with the emitting
    /// `file:line` when `source_location` asks for it. A text line is
    /// coloured only when stdout, where every line goes, is a terminal, and
    /// `NO_COLOR` set to anything but empty turns that off too
    /// (no-color.org): a pipe or a file never reads an escape code.
    pub fn new(format: LogFormat, source_location: bool) -> Self {
        Self::writing_to(
            format,
            source_location,
            ConsoleWriter::get(),
            io::stdout().is_terminal(),
        )
    }

    /// `terminal`: whether the stream `writer` reaches is one.
    fn writing_to<W>(format: LogFormat, source_location: bool, writer: W, terminal: bool) -> Self
    where
        W: for<'w> MakeWriter<'w> + Send + Sync + 'static,
    {
        // tracing-subscriber's default reads `NO_COLOR` but not the stream, so it
        // decides on a terminal alone.
        let layer = tracing_subscriber::fmt::layer().with_writer(writer);
        let layer = if terminal {
            layer
        } else {
            layer.with_ansi(false)
        };
        Self(if format.writes_json() {
            // `.json()` sets the field formatter only; the envelope is `JsonFormat`'s.
            layer
                .json()
                .event_format(JsonFormat::new(source_location))
                .boxed()
        } else {
            layer.event_format(TextFormat::new(source_location)).boxed()
        })
    }
}

impl<S: Subscriber> Layer<S> for ConsoleLayer<S> {
    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        self.0.on_event(event, ctx);
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use tracing::Dispatch;
    use tracing::level_filters::LevelFilter;
    use tracing_subscriber::Layer;
    use tracing_subscriber::Registry;
    use tracing_subscriber::fmt::MakeWriter;
    use tracing_subscriber::layer::SubscriberExt;

    use super::*;
    use crate::__private::{filter_dispatch, set_actor_id};
    use crate::Correlation;
    use crate::request_scope::with_request_scope;

    const ACTOR: &str = "01a0112ce24e75509be691162cbbab1f";

    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Captured {
        fn take(&self) -> String {
            let bytes = self.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
            String::from_utf8(bytes).expect("the formatter writes UTF-8")
        }
    }

    impl io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Captured {
        type Writer = Self;

        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    /// Emitted under the deepest span nesting the framework produces.
    fn emit_service_event() {
        let request = tracing::info_span!(
            "http.request",
            http.request.method = "POST",
            url.path = "/posts",
            client.address = "127.0.0.1"
        );
        let _request = request.enter();
        let operation = tracing::info_span!("mcp.operation");
        let _operation = operation.enter();
        tracing::debug!(target: "fixture::lane", title = "hello", "creating post");
    }

    async fn render(
        layer: impl tracing_subscriber::Layer<Registry> + Send + Sync + 'static,
        captured: Captured,
        actor: &str,
    ) -> (String, String, String) {
        let correlation = Correlation::minted(None);
        let trace_id = correlation.trace_id().to_string();
        let span_id = correlation.span_id().to_string();
        with_request_scope(None, correlation, async {
            set_actor_id(actor);
            tracing::subscriber::with_default(Registry::default().with(layer), emit_service_event);
        })
        .await;
        (captured.take(), trace_id, span_id)
    }

    async fn render_text(source_location: bool, ansi: bool) -> (String, String, String) {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .event_format(TextFormat::new(source_location))
            .with_ansi(ansi)
            .with_writer(captured.clone());
        render(layer, captured, ACTOR).await
    }

    async fn render_json(source_location: bool, actor: &str) -> (String, String, String) {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .json()
            .event_format(JsonFormat::new(source_location))
            .with_writer(captured.clone());
        render(layer, captured, actor).await
    }

    /// A span value that counts how often a layer formats it.
    struct Formatted<'a>(&'a AtomicUsize);

    impl fmt::Display for Formatted<'_> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.0.fetch_add(1, Ordering::Relaxed);
            f.write_str("span-value")
        }
    }

    /// Keeps the dispatch it is registered as, as a thread registering a
    /// callsite holds each for a moment.
    struct HeldElsewhere(std::sync::mpsc::Sender<Dispatch>);

    impl<S: Subscriber> Layer<S> for HeldElsewhere {
        fn on_register_dispatch(&self, subscriber: &Dispatch) {
            self.0
                .send(subscriber.clone())
                .expect("the test listens until it ends");
        }
    }

    #[test]
    fn a_refused_subscriber_held_by_another_thread_is_refused_all_the_same() {
        assert!(__private::install_global_subscriber(Registry::default()));
        let (holds, held) = std::sync::mpsc::channel();

        let installed =
            __private::install_global_subscriber(Registry::default().with(HeldElsewhere(holds)));

        held.try_recv().expect("the refused subscriber is held");
        assert!(!installed);
    }

    /// `tracing-subscriber`'s `fmt` layer formats a span's fields as it opens
    /// and again at each `record`, `JsonFields` re-parsing the whole object:
    /// the request span's cost, for formats that print no span state.
    #[test]
    fn the_console_writes_events_and_never_formats_a_span_s_fields() {
        for format in [LogFormat::Text, LogFormat::Json] {
            let formatted = AtomicUsize::new(0);
            let captured = Captured::default();
            let console = Registry::default().with(ConsoleLayer::writing_to(
                format,
                false,
                captured.clone(),
                false,
            ));
            tracing::subscriber::with_default(console, || {
                let span = tracing::info_span!(
                    "fixture.unit",
                    opened = %Formatted(&formatted),
                    recorded = tracing::field::Empty,
                );
                span.record("recorded", tracing::field::display(Formatted(&formatted)));
                let _entered = span.enter();
                tracing::info!(target: FIXTURE_TARGET, "inside the span");
            });

            assert_eq!(formatted.load(Ordering::Relaxed), 0, "{format:?}");
            let line = captured.take();
            assert!(line.contains("inside the span"), "{format:?}: {line}");
        }
    }

    /// What the console writes for one event, its stream a terminal or not.
    fn console_line(format: LogFormat, terminal: bool) -> String {
        let captured = Captured::default();
        let console = Registry::default().with(ConsoleLayer::writing_to(
            format,
            false,
            captured.clone(),
            terminal,
        ));
        tracing::subscriber::with_default(console, || {
            tracing::info!(target: FIXTURE_TARGET, field = "value", "coloured or not");
        });
        captured.take()
    }

    /// A text line reaching a pipe or a file carries no colour escape for its
    /// reader to strip; on a terminal, colour is the library's default, which
    /// `NO_COLOR` turns off; JSON never carries one.
    #[test]
    fn the_console_colours_a_text_line_on_a_terminal_alone() {
        let piped = console_line(LogFormat::Text, false);
        assert!(piped.contains("field=\"value\""), "{piped:?}");
        assert!(!piped.contains('\u{1b}'), "{piped:?}");

        let library_default = tracing_subscriber::fmt::Layer::<Registry>::default();
        let captured = Captured::default();
        let reference = Registry::default().with(
            library_default
                .event_format(TextFormat::new(false))
                .with_writer(captured.clone()),
        );
        tracing::subscriber::with_default(reference, || {
            tracing::info!(target: FIXTURE_TARGET, "the library's default");
        });
        assert_eq!(
            console_line(LogFormat::Text, true).contains('\u{1b}'),
            captured.take().contains('\u{1b}'),
            "on a terminal, the library's default — colour unless NO_COLOR is set — decides"
        );

        for terminal in [false, true] {
            let json = console_line(LogFormat::Json, terminal);
            assert!(json.contains("coloured or not"), "{json:?}");
            assert!(!json.contains('\u{1b}'), "{json:?}");
        }
    }

    /// The console resolves the profile where it is built: a line is JSON when
    /// the format the process reads says so, the profile's table sitting in
    /// `nest-rs-config`, which declares it.
    #[test]
    fn a_console_by_profile_writes_what_the_format_resolves_to() {
        let line = console_line(LogFormat::ByProfile, false);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(line.trim()).is_ok(),
            LogFormat::ByProfile.writes_json(),
            "{line:?}"
        );
        assert!(!LogFormat::Text.writes_json());
        assert!(LogFormat::Json.writes_json());
    }

    /// Outside the edge vocabulary, so it copies no real unit's literal.
    const FIXTURE_UNIT: &str = "fixture.line";

    /// A fixture stands in for a target; it may not be a live one.
    const FIXTURE_TARGET: &str = "fixture::lane";

    /// A plain `f64` beside the duration catches padding applied too widely.
    fn emit_operation_line(duration: f64) {
        tracing::info!(
            name: FIXTURE_UNIT,
            target: crate::operation_log::TARGET,
            message = FIXTURE_UNIT,
            method = "close_idle_views",
            outcome = crate::operation_log::OK,
            duration_ms = duration,
            backlog_ratio = 0.5,
        );
    }

    fn render_operation_line(format: LogFormat, duration: f64) -> String {
        let captured = Captured::default();
        let subscriber = if format.writes_json() {
            Registry::default().with(
                tracing_subscriber::fmt::layer()
                    .json()
                    .event_format(JsonFormat::new(false))
                    .with_writer(captured.clone())
                    .boxed(),
            )
        } else {
            Registry::default().with(
                tracing_subscriber::fmt::layer()
                    .event_format(TextFormat::new(false))
                    .with_ansi(false)
                    .with_writer(captured.clone())
                    .boxed(),
            )
        };
        tracing::subscriber::with_default(subscriber, || emit_operation_line(duration));
        captured.take()
    }

    #[test]
    fn the_console_pads_a_duration_to_the_resolution_the_formula_measures() {
        for (duration, rendered) in [
            (0.0, "0.000"),
            (0.04, "0.040"),
            (0.1, "0.100"),
            (12.0, "12.000"),
            (43.783, "43.783"),
        ] {
            let line = render_operation_line(LogFormat::Text, duration);
            assert!(
                line.contains(&format!("duration_ms={rendered} ")),
                "{duration} rendered wider or narrower than its peers: {line}",
            );
        }
    }

    #[test]
    fn no_other_number_on_the_line_is_padded() {
        let line = render_operation_line(LogFormat::Text, 0.04);

        assert!(line.contains("backlog_ratio=0.5\n"), "{line}");
        assert!(line.contains(r#"outcome="ok""#), "{line}");
        assert!(
            line.contains(&format!(
                "{}: {}",
                crate::operation_log::TARGET,
                FIXTURE_UNIT
            )),
            "{line}",
        );
    }

    #[test]
    fn the_json_record_keeps_the_duration_as_a_number() {
        let line = render_operation_line(LogFormat::Json, 0.04);

        let parsed: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|err| panic!("{err}\n{line}"));
        assert_eq!(
            parsed["fields"]["duration_ms"].as_f64(),
            Some(0.04),
            "{line}"
        );
    }

    #[tokio::test]
    async fn a_service_line_carries_the_trace_context_of_its_unit_of_work() {
        let (line, trace_id, span_id) = render_text(false, false).await;

        assert!(
            line.contains(r#"fixture::lane: creating post title="hello""#),
            "{line}"
        );
        assert!(line.contains(&format!("trace_id={trace_id}")), "{line}");
        assert!(line.contains(&format!("span_id={span_id}")), "{line}");
        assert!(line.contains(&format!("actor_id={ACTOR}")), "{line}");
    }

    #[tokio::test]
    async fn a_service_line_carries_nothing_of_the_spans_above_it() {
        let (line, ..) = render_text(false, false).await;

        assert!(!line.contains("http.request"), "{line}");
        assert!(!line.contains("mcp.operation"), "{line}");
        assert!(!line.contains("url.path"), "{line}");
        assert!(!line.contains("client.address"), "{line}");
    }

    #[tokio::test]
    async fn nesting_cannot_duplicate_what_the_line_carries() {
        let (line, ..) = render_text(false, false).await;

        assert_eq!(line.matches("trace_id=").count(), 1, "{line}");
        assert_eq!(line.matches("span_id=").count(), 1, "{line}");
        assert_eq!(line.matches("actor_id=").count(), 1, "{line}");
    }

    #[test]
    fn a_field_value_cannot_forge_a_second_line_or_hide_one() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .event_format(TextFormat::new(false))
            .with_ansi(false)
            .with_writer(captured.clone());
        let forged = "chat\n2026-01-01T00:00:00Z  WARN nest_rs::authn: forged \u{202E}\u{1b}[2J";
        tracing::subscriber::with_default(Registry::default().with(layer), || {
            tracing::warn!(target: "fixture::lane", event = %forged, "unknown event");
        });
        let line = captured.take();

        assert_eq!(line.trim_end().lines().count(), 1, "{line}");
        assert!(line.contains("\\n"), "{line}");
        assert!(!line.contains('\u{202E}'), "{line}");
        assert!(!line.contains('\u{1b}'), "{line}");
    }

    #[tokio::test]
    async fn an_event_outside_a_unit_of_work_carries_no_ids() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .event_format(TextFormat::new(false))
            .with_ansi(false)
            .with_writer(captured.clone());
        tracing::subscriber::with_default(Registry::default().with(layer), emit_service_event);
        let line = captured.take();

        assert!(line.contains("fixture::lane: creating post"), "{line}");
        assert!(!line.contains("trace_id"), "{line}");
        assert!(!line.contains("actor_id"), "{line}");
    }

    #[tokio::test]
    async fn the_json_record_carries_the_ids_at_the_top_level() {
        let (line, trace_id, span_id) = render_json(false, ACTOR).await;

        assert!(
            line.contains(&format!(r#""trace_id":"{trace_id}""#)),
            "{line}"
        );
        assert!(
            line.contains(&format!(r#""span_id":"{span_id}""#)),
            "{line}"
        );
        assert!(line.contains(&format!(r#""actor_id":"{ACTOR}""#)), "{line}");
        assert!(line.contains(r#""target":"fixture::lane""#), "{line}");
        assert!(!line.contains(r#""span""#), "{line}");
        assert!(!line.contains(r#""spans""#), "{line}");
        assert!(!line.contains("url.path"), "{line}");
    }

    #[tokio::test]
    async fn the_json_envelope_escapes_what_came_off_the_wire() {
        let (line, ..) = render_json(false, "a\"quote\"\nand a newline").await;

        assert!(
            line.contains(r#""actor_id":"a\"quote\"\nand a newline""#),
            "{line}"
        );
    }

    #[tokio::test]
    async fn the_text_format_quotes_what_came_off_the_wire() {
        async fn text_line(actor: &str) -> String {
            let captured = Captured::default();
            let layer = tracing_subscriber::fmt::layer()
                .event_format(TextFormat::new(false))
                .with_ansi(false)
                .with_writer(captured.clone());
            render(layer, captured, actor).await.0
        }

        let forged_line =
            text_line("user-7\n2026-09-15T00:00:00Z  WARN nest_rs::authz: forged\u{1b}[2K\\").await;
        assert_eq!(
            forged_line.matches('\n').count(),
            1,
            "one line: {forged_line}"
        );
        assert!(
            forged_line.contains(
                r#"actor_id="user-7\n2026-09-15T00:00:00Z  WARN nest_rs::authz: forged\u{1b}[2K\\""#
            ),
            "{forged_line}"
        );

        let forged_ids = text_line("alice trace_id=00000000000000000000000000000000").await;
        assert!(
            forged_ids.ends_with("actor_id=\"alice trace_id=00000000000000000000000000000000\"\n"),
            "{forged_ids}"
        );

        let unseen = text_line("a\u{2028}b\u{85}c\u{9b}d\u{202e}e\u{200b}f").await;
        assert!(
            unseen.contains(r#"actor_id="a\u{2028}b\u{85}c\u{9b}d\u{202e}e\u{200b}f""#),
            "{unseen}"
        );

        let usual = text_line("alice-42@example.com").await;
        assert!(
            usual.ends_with("actor_id=alice-42@example.com\n"),
            "{usual}"
        );
    }

    #[tokio::test]
    async fn source_location_is_the_formatter_s_knob_now_that_the_builder_s_is_inert() {
        assert!(!render_text(false, false).await.0.contains("logging.rs"));
        assert!(render_text(true, false).await.0.contains("logging.rs:"));
        assert!(
            render_json(true, ACTOR)
                .await
                .0
                .contains(r#""filename":"crates/nest-rs-core/src/logging.rs""#)
        );
    }

    #[tokio::test]
    async fn ansi_follows_the_writer() {
        assert!(!render_text(false, false).await.0.contains('\u{1b}'));
        assert!(render_text(false, true).await.0.contains(ANSI_DIM));
    }

    /// The envelope is hand-written; these are the values that break a naive escaper.
    #[tokio::test]
    async fn every_json_line_parses_however_hostile_the_values() {
        const HOSTILE: &[&str] = &[
            "\"",
            "\\",
            "\\\"",
            "\"\"",
            "\u{0}",
            "\u{1f}",
            "\u{7f}",
            "\ttab\tends\t",
            "é\"é",
            "\"leading",
            "trailing\"",
            "line\nbreak\r\nand\ttab",
            "🙂\\🙂",
        ];

        for actor in HOSTILE {
            let (line, ..) = render_json(true, actor).await;
            let parsed: serde_json::Value = serde_json::from_str(line.trim())
                .unwrap_or_else(|err| panic!("{actor:?} produced unparseable JSON: {err}\n{line}"));
            assert_eq!(
                parsed["actor_id"].as_str(),
                Some(*actor),
                "the value round-trips rather than merely surviving: {line}",
            );
            assert_eq!(parsed["target"].as_str(), Some(FIXTURE_TARGET));
            assert!(parsed["fields"].is_object(), "{line}");
        }
    }

    /// What a request's header may hold — every byte but the ASCII controls,
    /// tab aside — reads back as sent and forges nothing before it is parsed:
    /// no next line, no ANSI introducer, no reordering, no field.
    #[test]
    fn a_header_s_text_forges_nothing_in_a_json_field() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .json()
            .event_format(JsonFormat::new(false))
            .with_writer(captured.clone());
        let hostile = "x\",\"status\":200,\"y\":\"\u{85}forged\u{2028}\u{9b}31m\u{202e}\t\\";
        tracing::subscriber::with_default(Registry::default().with(layer), || {
            tracing::info!(target: "fixture::lane", user_agent = hostile, "asked");
        });
        let line = captured.take();

        let end = line.strip_suffix('\n').expect("a line ends");
        assert!(!end.contains(char::is_control), "{line:?}");
        assert!(!end.contains(['\u{2028}', '\u{202e}']), "{line:?}");
        let parsed: serde_json::Value = serde_json::from_str(end).expect("one JSON object");
        assert_eq!(
            parsed["fields"],
            serde_json::json!({ "message": "asked", "user_agent": hostile }),
            "{line}"
        );
    }

    #[test]
    fn a_message_recorded_as_a_str_cannot_forge_a_second_line() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .event_format(TextFormat::new(false))
            .with_ansi(false)
            .with_writer(captured.clone());
        let forged = "a\nFORGED WARN x \u{202E}";
        tracing::subscriber::with_default(Registry::default().with(layer), || {
            tracing::info!(target: "fixture::lane", message = forged);
        });
        let line = captured.take();

        assert_eq!(line.trim_end().lines().count(), 1, "{line}");
        assert!(!line.contains('\u{202E}'), "{line}");
    }

    #[derive(Debug)]
    struct Outer(std::io::Error);

    impl fmt::Display for Outer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("outer failed")
        }
    }

    impl std::error::Error for Outer {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn a_json_error_field_carries_its_causes_and_hides_nothing() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .json()
            .event_format(JsonFormat::new(false))
            .with_writer(captured.clone());
        tracing::subscriber::with_default(Registry::default().with(layer), || {
            let error = Outer(std::io::Error::other("disk \u{202E}full"));
            tracing::error!(
                target: "fixture::lane",
                error = &error as &(dyn std::error::Error + 'static),
                count = 3u64,
                "write failed"
            );
        });
        let line = captured.take();

        assert!(!line.contains('\u{202E}'), "{line}");
        let parsed: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|err| panic!("{err}\n{line}"));
        assert_eq!(
            parsed["fields"]["error"].as_str(),
            Some("outer failed: disk \u{202E}full"),
            "{line}"
        );
        assert_eq!(parsed["fields"]["count"].as_u64(), Some(3), "{line}");
        assert_eq!(
            parsed["fields"]["message"].as_str(),
            Some("write failed"),
            "{line}"
        );
    }

    #[test]
    fn json_fields_keep_the_shape_json_fields_wrote() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .json()
            .event_format(JsonFormat::new(false))
            .with_writer(captured.clone());
        tracing::subscriber::with_default(Registry::default().with(layer), || {
            tracing::info!(
                target: "fixture::lane",
                whole = 12.0_f64,
                nan = f64::NAN,
                a = 1u64,
                a = 2u64,
                "shape"
            );
        });
        let line = captured.take();

        assert!(line.contains("\"whole\":12.0"), "{line}");
        let parsed: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|err| panic!("{err}\n{line}"));
        assert!(parsed["fields"]["nan"].is_null(), "{line}");
        assert_eq!(parsed["fields"]["a"].as_u64(), Some(2), "{line}");
        assert_eq!(line.matches("\"a\":").count(), 1, "{line}");
    }

    #[test]
    fn a_json_integer_is_a_number_where_an_i64_holds_it_and_its_digits_past_it() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .json()
            .event_format(JsonFormat::new(false))
            .with_writer(captured.clone());
        tracing::subscriber::with_default(Registry::default().with(layer), || {
            tracing::info!(
                target: "fixture::lane",
                elapsed = 5000_u128,
                drift = -5000_i128,
                held = i64::MAX.unsigned_abs(),
                past = u64::MAX,
                widest = u128::MAX,
                lowest = i128::MIN,
                "integers"
            );
        });
        let line = captured.take();

        let parsed: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|err| panic!("{err}\n{line}"));
        let fields = &parsed["fields"];
        assert_eq!(fields["elapsed"].as_i64(), Some(5000), "{line}");
        assert_eq!(fields["drift"].as_i64(), Some(-5000), "{line}");
        assert_eq!(fields["held"].as_i64(), Some(i64::MAX), "{line}");
        for (name, digits) in [
            ("past", u64::MAX.to_string()),
            ("widest", u128::MAX.to_string()),
            ("lowest", i128::MIN.to_string()),
        ] {
            assert_eq!(fields[name].as_str(), Some(digits.as_str()), "{line}");
        }
    }

    #[test]
    fn a_json_line_outside_a_unit_of_work_still_parses() {
        let captured = Captured::default();
        let layer = tracing_subscriber::fmt::layer()
            .json()
            .event_format(JsonFormat::new(false))
            .with_writer(captured.clone());
        tracing::subscriber::with_default(Registry::default().with(layer), emit_service_event);
        let line = captured.take();

        let parsed: serde_json::Value =
            serde_json::from_str(line.trim()).unwrap_or_else(|err| panic!("{err}\n{line}"));
        assert!(parsed.get("trace_id").is_none(), "{line}");
        assert!(parsed.get("actor_id").is_none(), "{line}");
        assert_eq!(parsed["level"].as_str(), Some("DEBUG"), "{line}");
    }

    /// `line` is captured whatever the flag says, `file` is not.
    #[test]
    fn a_half_known_source_location_renders_without_a_dangling_separator() {
        let mut source = EventSource {
            target: Cow::Borrowed(FIXTURE_TARGET),
            file: None,
            line: Some(42),
            want_location: true,
        };
        let mut buf = String::new();
        source
            .write_location(&mut Writer::new(&mut buf))
            .expect("writing to a string cannot fail");
        assert_eq!(buf, "42:", "a line with no file is still legible: {buf:?}");

        buf.clear();
        source.line = None;
        source.file = Some(Cow::Borrowed("src/lib.rs"));
        source
            .write_location(&mut Writer::new(&mut buf))
            .expect("writing to a string cannot fail");
        assert_eq!(buf, "src/lib.rs:", "{buf:?}");
    }

    /// The environment `set` describes, every other variable unset.
    fn environment(set: &[(String, &str)]) -> impl Fn(&str) -> Option<OsString> {
        move |name: &str| {
            set.iter()
                .find(|(variable, _)| variable == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    /// The settings `set` describes, every other variable unset.
    fn settings_under(set: &[(String, &str)]) -> Result<LogSettings, LogSettingsError> {
        LogSettings::default().overlaid_from(environment(set))
    }

    #[cfg(unix)]
    #[test]
    fn a_value_that_is_not_utf8_is_refused_naming_its_variable() {
        use std::os::unix::ffi::OsStringExt as _;

        for variable in [
            RUST_LOG.to_owned(),
            EnvPrefix::var(var::FORMAT),
            EnvPrefix::var(var::SOURCE_LOCATION),
        ] {
            let refused = LogSettings::default()
                .overlaid_from(|name| {
                    (name == variable).then(|| OsString::from_vec(b"info\xff".to_vec()))
                })
                .expect_err("a value that is not UTF-8 is set, and parses as nothing");
            let said = refused.to_string();
            assert!(said.starts_with(&format!("{variable} ")), "{said}");
            assert!(!said.contains("info"), "the value is never quoted: {said}");
        }
    }

    #[test]
    fn every_setting_unset_or_blank_is_its_default() {
        let defaults = LogSettings {
            filter: "info".to_owned(),
            format: LogFormat::ByProfile,
            source_location: false,
        };
        assert_eq!(settings_under(&[]).expect("the defaults"), defaults);
        let blank = [
            (RUST_LOG.to_owned(), " "),
            (EnvPrefix::var(var::FORMAT), ""),
            (EnvPrefix::var(var::SOURCE_LOCATION), "  "),
        ];
        assert_eq!(settings_under(&blank).expect("the defaults"), defaults);
    }

    /// One default: the settings' format is the type's own, whose profile is
    /// read where the console is built.
    #[test]
    fn the_settings_default_format_is_the_types_own() {
        assert_eq!(LogSettings::default().format, LogFormat::default());
    }

    #[test]
    fn the_default_is_every_setting_unset() {
        assert_eq!(
            LogSettings::default(),
            settings_under(&[]).expect("the defaults")
        );
    }

    /// Settings set in code are the base the variables overlay: each variable
    /// set replaces its field alone, read and checked as `from_env` reads it,
    /// and a field no variable sets — or a blank one — keeps its value.
    #[test]
    fn a_base_keeps_each_field_no_variable_sets_and_takes_each_one_set() {
        let base = LogSettings {
            filter: "warn".to_owned(),
            format: LogFormat::Json,
            source_location: true,
        };
        let under = |set: &[(String, &str)]| base.clone().overlaid_from(environment(set));

        assert_eq!(under(&[]).expect("the base"), base);
        assert_eq!(
            under(&[
                (RUST_LOG.to_owned(), " "),
                (EnvPrefix::var(var::FORMAT), ""),
            ])
            .expect("the base"),
            base,
            "blank is unset"
        );

        let read = under(&[(EnvPrefix::var(var::FORMAT), "text")]).expect("a format");
        assert_eq!(
            (read.filter.as_str(), read.format, read.source_location),
            ("warn", LogFormat::Text, true)
        );
        let read = under(&[(RUST_LOG.to_owned(), "debug")]).expect("a filter");
        assert_eq!(
            (read.filter.as_str(), read.format, read.source_location),
            ("debug", LogFormat::Json, true)
        );
        let read = under(&[(EnvPrefix::var(var::SOURCE_LOCATION), "off")]).expect("a boolean");
        assert!(!read.source_location);

        let refused = under(&[(RUST_LOG.to_owned(), "billing=notalevel")]).expect_err("a level");
        assert!(
            matches!(&refused, LogSettingsError::Filter { setting, .. } if setting == RUST_LOG),
            "{refused:?}"
        );
    }

    /// A filter set in code is checked whatever the variables set, so every
    /// settings value the overlay returns holds a directive that parses: a
    /// lossy parse later would drop it with a line quoting it.
    #[test]
    fn a_filter_set_in_code_that_does_not_parse_is_refused_naming_the_field() {
        let base = LogSettings {
            filter: "billing=notalevel".to_owned(),
            ..LogSettings::default()
        };
        for set in [vec![], vec![(RUST_LOG.to_owned(), "debug")]] {
            let refused = base
                .clone()
                .overlaid_from(environment(&set))
                .expect_err("a filter set in code that does not parse");
            assert!(
                matches!(&refused, LogSettingsError::Filter { setting, .. } if setting == "LogSettings::filter"),
                "{refused:?}"
            );
            let said = refused.to_string();
            assert!(
                !said.contains("billing") && !said.contains("notalevel"),
                "{said}"
            );
        }
    }

    #[test]
    fn the_format_reads_its_two_names_trimmed_and_in_any_case() {
        for (raw, format) in [
            (" JSON ", LogFormat::Json),
            ("json", LogFormat::Json),
            ("text", LogFormat::Text),
            ("Text", LogFormat::Text),
        ] {
            let read = settings_under(&[(EnvPrefix::var(var::FORMAT), raw)]).expect(raw);
            assert_eq!(read.format, format, "{raw:?}");
        }
    }

    #[test]
    fn a_format_that_does_not_parse_is_refused_naming_the_variable_and_not_the_value() {
        let variable = EnvPrefix::var(var::FORMAT);
        let refused = settings_under(&[(variable.clone(), "jsno")]).expect_err("not a format");

        assert!(
            matches!(&refused, LogSettingsError::Format { var } if *var == variable),
            "{refused:?}"
        );
        let said = refused.to_string();
        assert!(said.contains(&variable), "{said}");
        assert!(!said.contains("jsno"), "{said}");
    }

    #[test]
    fn a_source_location_that_is_not_a_boolean_is_refused_naming_the_variable() {
        let variable = EnvPrefix::var(var::SOURCE_LOCATION);
        let refused = settings_under(&[(variable.clone(), "ture")]).expect_err("not a boolean");

        assert!(
            matches!(&refused, LogSettingsError::SourceLocation { var } if *var == variable),
            "{refused:?}"
        );
        let said = refused.to_string();
        assert!(said.contains(&variable) && !said.contains("ture"), "{said}");
        assert!(
            settings_under(&[(variable, "on")])
                .expect("a boolean")
                .source_location
        );
    }

    /// The filter is the ecosystem's `RUST_LOG`, read alone: the retired
    /// `<PREFIX>_LOG` sets nothing, whatever it holds — a directive that does
    /// not parse included, since nothing reads it.
    #[test]
    fn the_filter_is_rust_log_and_the_retired_prefixed_variable_sets_nothing() {
        let retired = EnvPrefix::var(RETIRED_FILTER);
        let read = settings_under(&[(retired.clone(), "debug")]).expect("the defaults");
        assert_eq!(read.filter, "info", "the retired variable opens nothing");

        let read = settings_under(&[(retired.clone(), "warn"), (RUST_LOG.to_owned(), "debug")])
            .expect("a filter");
        assert_eq!(read.filter, "debug", "RUST_LOG alone");

        assert!(
            settings_under(&[(retired, "billing=notalevel")]).is_ok(),
            "read by nothing, so refused by nothing"
        );

        let refused =
            settings_under(&[(RUST_LOG.to_owned(), "billing=notalevel")]).expect_err("refused");
        assert!(
            matches!(&refused, LogSettingsError::Filter { setting, .. } if setting == RUST_LOG),
            "{refused:?}"
        );
    }

    /// A set `<PREFIX>_LOG` is named, for the console to say once that nothing
    /// reads it; unset or blank, nothing is.
    #[test]
    fn the_retired_filter_is_named_when_set_and_only_then() {
        let retired = EnvPrefix::var(RETIRED_FILTER);
        let under = |set: &[(String, &str)]| retired_filter_set(environment(set));
        assert_eq!(under(&[(retired.clone(), "debug")]), Some(retired.clone()));
        assert_eq!(under(&[(retired, " ")]), None);
        assert_eq!(under(&[(RUST_LOG.to_owned(), "debug")]), None);
        assert_eq!(under(&[]), None);
    }

    #[test]
    fn a_wrong_level_is_said_by_its_kind_without_the_directive() {
        let refused = LogSettings::check_filter("billing=notalevel", "f").expect_err("a level");
        let said = refused.to_string();

        assert!(said.starts_with("f is not a log filter: "), "{said}");
        assert!(said.contains("a level is not one of"), "{said}");
        assert!(!said.contains("billing"), "{said}");
        assert!(!said.contains("notalevel"), "{said}");
    }

    #[test]
    fn a_malformed_directive_is_said_by_its_kind() {
        let said = LogSettings::check_filter("billing[charge", "f")
            .expect_err("an unclosed span")
            .to_string();
        assert!(said.contains("a directive is malformed"), "{said}");
        assert!(!said.contains("charge"), "{said}");
    }

    #[test]
    fn a_field_pattern_that_does_not_compile_is_said_by_its_kind_without_the_pattern() {
        let said = LogSettings::check_filter("billing[{card=sk_live(}]=debug", "f")
            .expect_err("a field pattern")
            .to_string();
        assert!(said.contains("a field filter does not parse"), "{said}");
        assert!(!said.contains("sk_live"), "{said}");
    }

    /// A library these tests clamp, as the crate wiring one declares it.
    const QUOTING: &str = "quoting_library";

    /// One of its modules, which its events' targets name.
    const QUOTING_MODULE: &str = "quoting_library::service";

    inventory::submit! { LibraryClamp::new(QUOTING, LevelFilter::WARN) }

    /// A library two crates clamp, each at its own level.
    const TWICE: &str = "twice_clamped";

    inventory::submit! { LibraryClamp::new(TWICE, LevelFilter::INFO) }
    inventory::submit! { LibraryClamp::new(TWICE, LevelFilter::ERROR) }

    /// A library clamped at `info`, looser than a filter may be.
    const CHATTY: &str = "chatty_library::protocol";

    inventory::submit! { LibraryClamp::new("chatty_library", LevelFilter::INFO) }

    /// Filters stricter than a clamp, each with the level it leaves the
    /// process: a bare level, `off`, and one naming a single target.
    const STRICTER: [(&str, LevelFilter); 4] = [
        ("warn", LevelFilter::WARN),
        ("error", LevelFilter::ERROR),
        ("off", LevelFilter::OFF),
        ("billing=debug", LevelFilter::DEBUG),
    ];

    /// Whether `$dispatch` writes an event on `$target` at `$level`.
    macro_rules! writes {
        ($dispatch:expr, $target:expr, $level:ident) => {
            tracing::dispatcher::with_default(&$dispatch, || {
                tracing::event_enabled!(target: $target, Level::$level)
            })
        };
    }

    #[test]
    fn a_clamped_library_writes_nothing_below_its_level_under_the_default_or_a_bare_level() {
        let default = settings_under(&[]).expect("the defaults").filter;
        for directive in [default.as_str(), "debug", "trace"] {
            let dispatch = filter_dispatch(directive);
            assert!(!writes!(dispatch, QUOTING_MODULE, TRACE), "{directive}");
            assert!(!writes!(dispatch, QUOTING_MODULE, DEBUG), "{directive}");
            assert!(!writes!(dispatch, QUOTING_MODULE, INFO), "{directive}");
            assert!(writes!(dispatch, QUOTING_MODULE, WARN), "{directive}");
            assert!(writes!(dispatch, QUOTING, ERROR), "{directive}");
        }
    }

    /// `EnvFilter` keeps the later of two directives for one target, and the
    /// developer's come after the clamps.
    #[test]
    fn a_directive_naming_the_library_or_one_of_its_modules_replaces_its_clamp() {
        let opened = filter_dispatch("info,quoting_library=debug");
        assert!(writes!(opened, QUOTING_MODULE, DEBUG));
        assert!(!writes!(opened, QUOTING_MODULE, TRACE));

        let one_module = filter_dispatch("info,quoting_library::service=trace");
        assert!(writes!(one_module, QUOTING_MODULE, TRACE));
        assert!(!writes!(one_module, "quoting_library::client", INFO));

        let closed = filter_dispatch("trace,quoting_library=off");
        assert!(!writes!(closed, QUOTING_MODULE, ERROR));
    }

    /// A clamp narrows the filter: under one stricter than the clamp, the
    /// library writes what the filter writes, and nothing a filter naming
    /// another target alone leaves closed.
    #[test]
    fn a_clamp_never_opens_what_the_filter_closes() {
        for (directive, _) in STRICTER {
            assert!(
                !writes!(filter_dispatch(directive), CHATTY, INFO),
                "{directive}"
            );
        }
        let warn = filter_dispatch("warn");
        assert!(writes!(warn, CHATTY, WARN));
        assert!(writes!(warn, QUOTING_MODULE, WARN));

        let error = filter_dispatch("error");
        assert!(!writes!(error, CHATTY, WARN));
        assert!(writes!(error, QUOTING_MODULE, ERROR));

        let off = filter_dispatch("off");
        assert!(!writes!(off, QUOTING_MODULE, ERROR));
        assert!(!writes!(off, CHATTY, ERROR));

        let one_target = filter_dispatch("billing=debug");
        assert!(writes!(one_target, "billing::service", DEBUG));
        assert!(!writes!(one_target, CHATTY, ERROR));
        assert!(!writes!(one_target, QUOTING_MODULE, ERROR));
    }

    /// The process's level is the filter's: a clamp raises neither `tracing`'s
    /// nor, once installed, `log`'s.
    #[test]
    fn the_clamps_leave_the_level_the_filter_sets() {
        for (directive, level) in STRICTER {
            let dispatch = filter_dispatch(directive);
            assert_eq!(LevelFilter::current(), level, "{directive}");
            drop(dispatch);
        }
    }

    #[test]
    fn a_library_clamped_twice_keeps_the_stricter_level() {
        let dispatch = filter_dispatch("trace");
        assert!(!writes!(dispatch, TWICE, WARN));
        assert!(writes!(dispatch, TWICE, ERROR));
    }

    #[test]
    fn the_framework_s_and_the_app_s_targets_are_never_clamped() {
        let dispatch = filter_dispatch("trace");
        assert!(writes!(dispatch, crate::target::APP, TRACE));
        assert!(writes!(dispatch, "billing::service", TRACE));
    }

    /// A span directive opens what runs inside the span it names, a clamped
    /// library's events included: `EnvFilter`'s rule, which no clamp narrows.
    #[test]
    fn a_span_directive_opens_a_clamped_library_inside_its_span() {
        tracing::dispatcher::with_default(&filter_dispatch("info,[audited]=debug"), || {
            assert!(!tracing::event_enabled!(target: QUOTING_MODULE, Level::DEBUG));
            let audited = tracing::info_span!("audited");
            let _inside = audited.enter();
            assert!(tracing::event_enabled!(target: QUOTING_MODULE, Level::DEBUG));
        });
    }

    #[test]
    fn the_console_subscriber_applies_the_clamps_in_both_formats() {
        for format in [LogFormat::Text, LogFormat::Json] {
            let console = Dispatch::new(console(&LogSettings {
                filter: "trace".to_owned(),
                format,
                source_location: false,
            }));
            assert!(!writes!(console, QUOTING_MODULE, INFO), "{format:?}");
            assert!(writes!(console, QUOTING_MODULE, WARN), "{format:?}");
            assert!(writes!(console, crate::target::APP, TRACE), "{format:?}");
        }
    }

    #[test]
    fn the_console_subscriber_never_opens_what_its_filter_closes_in_either_format() {
        for format in [LogFormat::Text, LogFormat::Json] {
            for (directive, level) in STRICTER {
                let console = Dispatch::new(console(&LogSettings {
                    filter: directive.to_owned(),
                    format,
                    source_location: false,
                }));
                assert_eq!(LevelFilter::current(), level, "{format:?} {directive}");
                assert!(!writes!(console, CHATTY, INFO), "{format:?} {directive}");
                assert_eq!(
                    writes!(console, QUOTING_MODULE, ERROR),
                    directive != "off" && directive != "billing=debug",
                    "{format:?} {directive}"
                );
            }
        }
    }

    /// A layer keeping the target and level of each event it is told.
    #[derive(Clone, Default)]
    struct Heard(Arc<Mutex<Vec<(String, Level)>>>);

    impl<S: Subscriber> Layer<S> for Heard {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            let metadata = event.metadata();
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((metadata.target().to_owned(), *metadata.level()));
        }
    }

    #[test]
    fn a_layer_beside_the_console_is_told_nothing_the_filter_or_a_clamp_closes() {
        let heard = Heard::default();
        let settings = LogSettings {
            filter: "debug,billing=off".to_owned(),
            format: LogFormat::Text,
            source_location: false,
        };
        let layer = heard.clone().with_filter(LevelFilter::TRACE);
        tracing::subscriber::with_default(console_with(&settings, layer), || {
            assert_eq!(LevelFilter::current(), LevelFilter::DEBUG);
            tracing::info!(target: QUOTING_MODULE, "a payload quoted");
            tracing::error!(target: "billing", "a card refused");
            tracing::trace!(target: FIXTURE_TARGET, "a step");
            tracing::warn!(target: QUOTING_MODULE, "a connection reset");
            tracing::debug!(target: FIXTURE_TARGET, "a line");
        });
        assert_eq!(
            *heard.0.lock().unwrap_or_else(PoisonError::into_inner),
            [
                (QUOTING_MODULE.to_owned(), Level::WARN),
                (FIXTURE_TARGET.to_owned(), Level::DEBUG),
            ]
        );
    }

    /// On one layer — the OTLP log appender's shape — the filter narrows as it
    /// does a whole subscriber.
    #[test]
    fn the_filter_on_one_layer_never_opens_what_its_directive_closes() {
        let layer = |directive| {
            Dispatch::new(Registry::default().with(
                tracing_subscriber::layer::Identity::new().with_filter(log_filter(directive)),
            ))
        };
        let warn = layer("warn");
        assert_eq!(LevelFilter::current(), LevelFilter::WARN);
        assert!(!writes!(warn, CHATTY, INFO));
        assert!(writes!(warn, CHATTY, WARN));
        drop(warn);

        let trace = layer("trace");
        assert!(!writes!(trace, QUOTING_MODULE, INFO));
        assert!(writes!(trace, crate::target::APP, TRACE));
    }

    /// Installed, the console leaves `log` at the filter's level too.
    #[test]
    fn the_installed_console_leaves_log_at_the_filter_s_level() {
        assert!(install_console(&LogSettings {
            filter: "warn".to_owned(),
            format: LogFormat::Text,
            source_location: false,
        }));
        assert_eq!(LevelFilter::current(), LevelFilter::WARN);
        assert_eq!(log::max_level(), log::LevelFilter::Warn);
        assert!(!tracing::event_enabled!(target: CHATTY, Level::INFO));
    }

    #[test]
    fn a_clamp_names_a_library_and_never_the_framework() {
        for target in [
            "",
            "a b",
            "rmcp=off",
            "nest",
            "nest_rs",
            "nest_rs::http",
            "nest_rs_core",
        ] {
            let refused = std::panic::catch_unwind(|| LibraryClamp::new(target, LevelFilter::WARN));
            assert!(refused.is_err(), "{target:?} is no library's target");
        }
        let nothing = std::panic::catch_unwind(|| LibraryClamp::new("rmcp", LevelFilter::TRACE));
        assert!(nothing.is_err(), "a clamp at `trace` clamps nothing");
        for target in ["rmcp", "opentelemetry-otlp", "sqlx_postgres", "h2::proto"] {
            assert_eq!(LibraryClamp::new(target, LevelFilter::OFF).target, target);
        }
    }

    #[test]
    fn a_process_outside_the_kernel_s_main_writes_its_console_directly() {
        let console = ConsoleWriter::get();

        assert!(!console.queued(), "a test binary is never queued");
        assert_eq!(format!("{console:?}"), r#"ConsoleWriter("direct")"#);
        flush_console();
    }

    /// A stdout that takes nothing until its gate is released, then every
    /// write, each recorded whole; it says when its first write began.
    struct GatedStdout {
        gate: Option<std::sync::mpsc::Receiver<()>>,
        began: Option<std::sync::mpsc::Sender<()>>,
        lines: Arc<Mutex<Vec<String>>>,
    }

    impl io::Write for GatedStdout {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if let Some(began) = self.began.take() {
                began.send(()).unwrap_or_default();
            }
            if let Some(gate) = self.gate.take() {
                gate.recv().unwrap_or_default();
            }
            self.lines
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(String::from_utf8_lossy(buf).into_owned());
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A stdout whose reader went away.
    struct ClosedStdout;

    impl io::Write for ClosedStdout {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A queue of `capacity` lines, its writer thread writing to `out`.
    fn queue_writing_to(capacity: usize, out: impl io::Write + Send + 'static) -> Arc<Queue> {
        writing_to(Queue::new(capacity, BATCH_WINDOW), out)
    }

    /// `queue`, its writer thread writing to `out`.
    fn writing_to(queue: Queue, out: impl io::Write + Send + 'static) -> Arc<Queue> {
        let queue = Arc::new(queue);
        let writer = Arc::clone(&queue);
        std::thread::spawn(move || writer.write_out(out));
        queue
    }

    #[test]
    fn a_writer_thread_that_cannot_start_leaves_stdout_written_directly_and_says_so() {
        let mut said = String::new();
        let queue = started(
            |_| Err(io::Error::other("no thread\nforged=line")),
            |line| said = line.to_string(),
        );
        assert!(queue.is_none(), "the console falls back to a direct stdout");
        assert!(
            said.starts_with(
                "nestrs: the console queue could not start, so stdout is written directly: "
            ),
            "{said}"
        );
        assert!(!said.contains('\n'), "one line, escaped: {said:?}");

        let mut asked = false;
        let queue = started(
            |_| {
                asked = true;
                Ok(())
            },
            |_| panic!("nothing to say"),
        );
        assert!(queue.is_some() && asked, "a started writer keeps the queue");
    }

    #[test]
    fn a_line_that_finds_the_queue_full_is_dropped_and_counted() {
        let queue = Queue::new(2, BATCH_WINDOW);

        for line in ["one\n", "two\n", "three\n"] {
            queue.push(line.as_bytes());
        }

        let state = queue.state();
        assert_eq!(state.lines.bytes, b"one\ntwo\n");
        assert_eq!(state.lines.len(), 2);
        assert_eq!((state.taken, state.dropped), (2, 1));
    }

    #[test]
    fn the_lines_after_the_one_that_woke_the_writer_leave_with_it_once_an_exit_waits() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let window = Duration::from_secs(600);
        let queue = writing_to(
            Queue::new(8, window),
            GatedStdout {
                gate: None,
                began: None,
                lines: Arc::clone(&written),
            },
        );
        let idle_by = Instant::now() + Duration::from_secs(10);
        while !queue.state().writer_idle {
            assert!(Instant::now() < idle_by, "the writer waits for a line");
            std::thread::sleep(Duration::from_millis(1));
        }
        queue.push(b"one\n");
        // Time enough for a writer that would not gather to write `one` alone.
        std::thread::sleep(Duration::from_millis(50));
        queue.push(b"two\n");
        queue.push(b"three\n");

        // A writer the exit did not wake gathers for the whole window, ten times
        // what the exit waits, so only a woken one is written within it; a
        // loaded machine slows a woken one, never by that much.
        assert!(
            queue.written_within(window / 10),
            "the exit cut the window short"
        );
        let written = written.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(written, ["one\ntwo\nthree\n"]);
    }

    /// A stdout that takes `room` bytes, then refuses.
    struct FillingStdout {
        room: usize,
    }

    impl io::Write for FillingStdout {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.room == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let taken = buf.len().min(self.room).min(3);
            self.room -= taken;
            Ok(taken)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_batch_stdout_refuses_midway_counts_each_line_it_did_not_take_whole() {
        let mut batch = Batch::default();
        for line in ["one\n", "two\n", "three\n"] {
            batch.push(line.as_bytes());
        }

        let whole = batch.write_to(&mut FillingStdout { room: 4 });
        let cut = batch.write_to(&mut FillingStdout { room: 6 });
        let all = batch.write_to(&mut FillingStdout { room: 64 });

        assert_eq!(whole.map_err(|(left, _)| left), Err(2), "`one` went whole");
        assert_eq!(cut.map_err(|(left, _)| left), Err(2), "`two` was cut");
        assert_eq!(all.map_err(|(left, _)| left), Ok(()));
    }

    #[test]
    fn an_exit_waits_until_every_line_queued_before_it_is_written() {
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let written = Arc::new(Mutex::new(Vec::new()));
        let queue = queue_writing_to(
            8,
            GatedStdout {
                gate: Some(gate),
                began: None,
                lines: Arc::clone(&written),
            },
        );
        for line in ["one\n", "two\n", "three\n"] {
            queue.push(line.as_bytes());
        }
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(release);
        });

        assert!(
            queue.written_within(Duration::from_secs(10)),
            "stdout took every line inside the bound"
        );
        let written = written.lock().unwrap_or_else(|e| e.into_inner()).concat();
        assert_eq!(written, "one\ntwo\nthree\n");
    }

    #[test]
    fn the_lines_filed_while_stdout_takes_a_write_leave_in_one_write() {
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let (began, writing) = std::sync::mpsc::channel::<()>();
        let written = Arc::new(Mutex::new(Vec::new()));
        let queue = queue_writing_to(
            8,
            GatedStdout {
                gate: Some(gate),
                began: Some(began),
                lines: Arc::clone(&written),
            },
        );
        queue.push(b"one\n");
        writing
            .recv_timeout(Duration::from_secs(10))
            .expect("the writer took the first line");
        for line in ["two\n", "three\n", "four\n"] {
            queue.push(line.as_bytes());
        }
        drop(release);

        assert!(queue.written_within(Duration::from_secs(10)));
        let written = written.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(written, ["one\n", "two\nthree\nfour\n"]);
    }

    #[test]
    fn an_exit_stops_waiting_at_its_bound() {
        let (_never_released, gate) = std::sync::mpsc::channel::<()>();
        let queue = queue_writing_to(
            8,
            GatedStdout {
                gate: Some(gate),
                began: None,
                lines: Arc::default(),
            },
        );
        queue.push(b"held\n");
        let bound = Duration::from_millis(200);
        let started = Instant::now();

        assert!(
            !queue.written_within(bound),
            "the exit stopped waiting for a line stdout never took"
        );
        let took = started.elapsed();
        assert!(took >= bound, "and not before its bound: {took:?}");
    }

    #[test]
    fn a_line_stdout_refuses_is_dropped_and_counted_without_holding_an_exit() {
        let queue = queue_writing_to(8, ClosedStdout);
        queue.push(b"one\n");
        queue.push(b"two\n");

        assert!(queue.written_within(Duration::from_secs(10)));
        let state = queue.state();
        assert_eq!((state.taken, state.done, state.dropped), (2, 2, 2));
    }

    #[test]
    fn a_valid_directive_passes_the_check() {
        LogSettings::check_filter("debug,hyper=warn,billing[charge{card}]=trace", "f")
            .expect("valid");
    }

    /// `EnvFilter` matches a target by raw `starts_with`, not by `::` segment —
    /// the property the no-prefix target rule rests on. Proving it needs a
    /// strict prefix of a real target, one nothing declares.
    #[test]
    fn a_directive_matches_a_target_by_raw_prefix_not_by_segment() {
        let family = crate::operation_log::TARGET;
        let prefix = &family[..family.len() - 5];
        assert!(
            family.starts_with(prefix) && prefix != family,
            "the fixture must be a strict prefix of a real target: {prefix} / {family}",
        );

        let captured = Captured::default();
        let subscriber = Registry::default()
            .with(EnvFilter::new(format!("info,{prefix}=off")))
            .with(
                tracing_subscriber::fmt::layer()
                    .event_format(TextFormat::new(false))
                    .with_ansi(false)
                    .with_writer(captured.clone()),
            );
        tracing::subscriber::with_default(subscriber, || emit_operation_line(0.5));

        assert!(
            captured.take().is_empty(),
            "`{prefix}=off` must silence `{family}` — a segment matcher would let it \
             through, and the no-prefix rule would guard a property nothing has",
        );
    }

    #[test]
    fn the_family_toggle_leaves_a_target_it_does_not_prefix_alone() {
        let captured = Captured::default();
        let subscriber = Registry::default()
            .with(EnvFilter::new(format!(
                "info,{}=off",
                crate::operation_log::TARGET
            )))
            .with(
                tracing_subscriber::fmt::layer()
                    .event_format(TextFormat::new(false))
                    .with_ansi(false)
                    .with_writer(captured.clone()),
            );

        tracing::subscriber::with_default(subscriber, || {
            emit_operation_line(0.5);
            tracing::warn!(
                target: crate::target::APP,
                phase = "boot",
                "a neighbour the family toggle must leave alone",
            );
        });

        let out = captured.take();
        assert!(!out.contains(FIXTURE_UNIT), "the family is off: {out}");
        assert!(
            out.contains("a neighbour the family toggle must leave alone"),
            "a target the family does not prefix is not the family's to silence: {out}",
        );
    }
}
