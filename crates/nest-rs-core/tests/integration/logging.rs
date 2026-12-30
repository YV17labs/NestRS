//! Covers `src/logging.rs` — the console settings the kernel's subscriber reads
//! at boot, and the console it writes to under `#[nest_rs::main]`. Both are
//! process-wide, so each case runs in a [`ChildProcess`] of its own.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use nest_rs_core::logging::{
    CONSOLE_FLUSH_TIMEOUT, CONSOLE_QUEUE_LINES, LogSettings, install_console, install_console_with,
    var,
};
use nest_rs_core::{App, EnvPrefix, module};
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;

use crate::ChildProcess;

const CHILD_TEST: &str = "logging::logging_child_process";

/// What a child prints once its boot returned an app.
const BOOTED: &str = "LOGGING-CHILD BOOTED";

/// What a child prints, before the error's chain, once its boot refused.
const REFUSED: &str = "LOGGING-CHILD REFUSED";

#[module]
struct Bare;

/// What a child under `#[nest_rs::main]` says on stderr — its stdout is the
/// console under test.
const CONSOLE_CHILD: &str = "CONSOLE-CHILD";

/// Its lines all filed, and the runtime still answering.
const LOGGED: &str = "CONSOLE-CHILD LOGGED";

/// Its lines not filed within the bound: the runtime waited on its stdout.
const STALLED: &str = "CONSOLE-CHILD STALLED";

/// The event the console files once it dropped lines.
const DROPPED: &str = "log lines dropped while the console was stalled";

/// Far more than a pipe and the console's queue hold together.
const LINES: usize = 100_000;

const TASKS: usize = 8;

/// Half what the console's queue holds, so a stdout nobody reads drops none.
const QUEUED_LINES: usize = CONSOLE_QUEUE_LINES / 2;

const FIXTURE_TARGET: &str = "nest_rs::fixture";

/// The line a signal exiting at once files last.
const EXITING: &str =
    "shutdown signal received on the way down: exiting at once, abandoning what still runs";

#[test]
fn logging_child_process() {
    match crate::child_role().as_deref() {
        Some("boot") => boot(),
        Some("stalled-exit") => {
            let _ = console_child("stalled-exit".to_owned());
            // libtest's own report would go to the stdout nobody reads.
            std::process::exit(0);
        }
        Some(role @ ("stalled" | "queued-exit" | "queued-signal")) => {
            let _ = console_child(role.to_owned());
        }
        Some("app-less") => {
            let _ = app_less_child();
        }
        Some("retired-filter") => {
            let _ = retired_filter_child();
        }
        Some("filing-layer") => filing_layer_child(),
        Some("filing-field") => {
            let _ = filing_field_child();
        }
        Some("refused-install") => {
            let _ = refused_install_child();
        }
        Some("beside-layer") => {
            let _ = beside_layer_child();
        }
        Some("stalled-beside-layer") => {
            let _ = stalled_beside_layer_child();
        }
        Some("panicking-layer") => {
            let _ = panicking_layer_child();
        }
        Some("stalled-panicking-layer") => {
            let _ = stalled_panicking_layer_child();
        }
        Some("app-less-log-logger") => {
            log::set_logger(&STDERR_LOGGER).expect("the child's first `log` logger");
            log::set_max_level(log::LevelFilter::Info);
            let _ = app_less_child();
        }
        _ => {}
    }
}

#[nest_rs_core::main]
async fn console_child(role: String) -> anyhow::Result<()> {
    let app = App::builder().module::<Bare>().build().await?;
    match role.as_str() {
        "queued-exit" => file_lines_the_exit_writes(),
        "queued-signal" => {
            // No app left to drain, so the first signal exits at once.
            drop(app);
            file_lines_the_exit_writes();
            std::future::pending::<()>().await;
        }
        "stalled-exit" => file_lines_nobody_reads().await,
        _ => {
            file_lines_nobody_reads().await;
            wait_for_release().await;
        }
    }
    Ok(())
}

/// A `debug` line a filter at `info` closes.
const RETIRED_DEBUG: &str = "a line only the retired filter would open";

/// The line the console says a set `<PREFIX>_LOG` with: every retired
/// variable's.
const RETIRED_SAID: &str = nest_rs_core::__private::RETIRED_VARIABLE;

/// An app booted twice under a set `<PREFIX>_LOG`, filing a `debug` line.
#[nest_rs_core::main]
async fn retired_filter_child() -> anyhow::Result<()> {
    App::builder().module::<Bare>().build().await?;
    App::builder().module::<Bare>().build().await?;
    tracing::debug!(target: FIXTURE_TARGET, step = 1, "{RETIRED_DEBUG}");
    Ok(())
}

/// The line a fixture's own line makes another file while it is written.
const FILED_INSIDE: &str = "a line filed while another is written";

/// The line whose writing files [`FILED_INSIDE`].
const FILING: &str = "a line whose writing files another";

/// Where [`FILED_INSIDE`] is filed: never [`FIXTURE_TARGET`], whose lines file it.
const INSIDE_TARGET: &str = "nest_rs::inside";

/// An event's fields as a layer is told them, each its `Debug` text.
#[derive(Default)]
struct ToldFields(serde_json::Map<String, serde_json::Value>);

impl Visit for ToldFields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .insert(field.name().to_owned(), format!("{value:?}").into());
    }
}

/// A layer of an app's own that says each event it is told on stderr, and files
/// a line as it is handed one of the fixture's.
struct Filing;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Filing {
    #[expect(
        clippy::print_stderr,
        reason = "the child's stdout is the console under test; stderr is the protocol"
    )]
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let metadata = event.metadata();
        let mut told = ToldFields::default();
        event.record(&mut told);
        let told = serde_json::json!({
            "target": metadata.target(),
            "filename": metadata.file(),
            "line_number": metadata.line(),
            "fields": told.0,
        });
        eprintln!("{BESIDE} {told}");
        if metadata.target() == FIXTURE_TARGET {
            tracing::info!(target: INSIDE_TARGET, "{FILED_INSIDE}");
        }
    }
}

/// The kernel's console with [`Filing`] beside it, then one line of the
/// fixture's and one record of the `log` crate.
#[nest_rs_core::main]
async fn filing_layer_child() {
    let settings = LogSettings::from_env().expect("the parent's settings");
    install_console_with(&settings, Filing).expect("the process's first subscriber");
    tracing::info!(target: FIXTURE_TARGET, "{FILING}");
    log::info!(target: FIXTURE_TARGET, "{LOG_LINE}");
}

/// What a child with a layer beside its console says on stderr.
const BESIDE: &str = "BESIDE-CHILD";

/// The one line it files.
const COUNTED: &str = "a line the layer beside the console counts";

/// A layer of an app's own counting the fixture's events it is told.
#[derive(Clone, Default)]
struct FixtureCount(Arc<AtomicU64>);

impl FixtureCount {
    fn total(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for FixtureCount {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == FIXTURE_TARGET {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The console installed with one [`FixtureCount`] beside it, a second install
/// refused with another, then an app built and [`COUNTED`] filed.
#[nest_rs_core::main]
#[expect(
    clippy::print_stderr,
    reason = "the child's stdout is the console under test; stderr is the protocol"
)]
async fn beside_layer_child() -> anyhow::Result<()> {
    let settings = LogSettings::from_env()?;
    let (first, second) = (FixtureCount::default(), FixtureCount::default());
    install_console_with(&settings, first.clone())?;
    let refused = install_console_with(&settings, second.clone())
        .expect_err("the process has a subscriber already");
    let _app = App::builder().module::<Bare>().build().await?;
    tracing::error!(target: FIXTURE_TARGET, "{COUNTED}");
    eprintln!(
        "{BESIDE} first={} second={} refused={refused}",
        first.total(),
        second.total()
    );
    Ok(())
}

/// A [`FixtureCount`] beside a console whose stdout nobody reads, and what it
/// was told of the [`LINES`] filed.
#[nest_rs_core::main]
#[expect(
    clippy::print_stderr,
    reason = "the child's stdout is the console under test; stderr is the protocol"
)]
async fn stalled_beside_layer_child() -> anyhow::Result<()> {
    let count = FixtureCount::default();
    install_console_with(&LogSettings::from_env()?, count.clone())?;
    file_lines_nobody_reads().await;
    eprintln!("{BESIDE} told={}", count.total());
    wait_for_release().await;
    Ok(())
}

/// A layer of an app's own spawning a task for each `warn` it is told, which
/// panics on a thread outside the runtime.
struct Spawning;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Spawning {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if *event.metadata().level() == tracing::Level::WARN {
            tokio::spawn(async {});
        }
    }
}

/// The line a thread outside the runtime files, on which [`Spawning`] panics.
const OUTSIDE: &str = "a line filed outside the runtime";

/// The line filed once [`Spawning`] panicked.
const AFTERWARDS: &str = "a line filed after the layer panicked";

/// [`Spawning`] beside the console, told [`OUTSIDE`] by a plain thread.
#[nest_rs_core::main]
async fn panicking_layer_child() -> anyhow::Result<()> {
    install_console_with(&LogSettings::from_env()?, Spawning)?;
    std::thread::spawn(|| tracing::warn!(target: FIXTURE_TARGET, "{OUTSIDE}"))
        .join()
        .expect("the thread filing the line returns");
    tracing::info!(target: FIXTURE_TARGET, "{AFTERWARDS}");
    Ok(())
}

/// [`Spawning`] beside a console whose stdout nobody reads, told the dropped
/// lines' `warn` by the console's own thread.
#[nest_rs_core::main]
async fn stalled_panicking_layer_child() -> anyhow::Result<()> {
    install_console_with(&LogSettings::from_env()?, Spawning)?;
    file_lines_nobody_reads().await;
    wait_for_release().await;
    tracing::info!(target: FIXTURE_TARGET, "{AFTERWARDS}");
    Ok(())
}

/// A field whose text files a line as the console writes it.
struct Filed;

impl std::fmt::Display for Filed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        tracing::info!(target: INSIDE_TARGET, "{FILED_INSIDE}");
        f.write_str("filed")
    }
}

/// The console an app installs, then one line carrying [`Filed`].
#[nest_rs_core::main]
async fn filing_field_child() -> anyhow::Result<()> {
    let _app = App::builder().module::<Bare>().build().await?;
    tracing::info!(target: FIXTURE_TARGET, value = %Filed, "{FILING}");
    Ok(())
}

/// The console installed, a second install under a more verbose filter refused,
/// then one line carrying [`Filed`].
#[nest_rs_core::main]
async fn refused_install_child() -> anyhow::Result<()> {
    let settings = LogSettings::from_env()?;
    assert!(install_console(&settings), "the process's first subscriber");
    let level = LevelFilter::current();
    let mut verbose = settings;
    verbose.filter = "trace".to_owned();
    assert!(!install_console(&verbose), "the process has one already");
    assert_eq!(LevelFilter::current(), level, "the kept subscriber's");
    tracing::info!(target: FIXTURE_TARGET, value = %Filed, "{FILING}");
    Ok(())
}

/// File [`QUEUED_LINES`], which the queue holds whatever stdout does, and say
/// so on stderr.
#[expect(
    clippy::print_stderr,
    reason = "the child's stdout is the console under test; stderr is the protocol"
)]
fn file_lines_the_exit_writes() {
    for line in 0..QUEUED_LINES {
        tracing::info!(target: FIXTURE_TARGET, line, "a line the exit writes");
    }
    eprintln!("{LOGGED}");
}

/// What an app-less child says on stderr once it installed the console twice.
const INSTALLED: &str = "APP-LESS-CHILD INSTALLED";

/// The line an app-less child files through the console it installed.
const APP_LESS_LINE: &str = "a line no app files";

/// The record an app-less child files through the `log` facade.
const LOG_LINE: &str = "a line through the log facade";

/// What a `log` logger set before the console says on stderr, before each
/// record it receives.
const LOG_LOGGER: &str = "LOG-LOGGER";

/// The event the console files when a `log` logger was set before it.
const LOG_KEPT: &str = "a `log` logger was already set: `log` records keep it, and only `tracing` events reach the subscriber installed";

struct StderrLogger;

impl log::Log for StderrLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    #[expect(
        clippy::print_stderr,
        reason = "the child's stdout is the console under test; stderr is the protocol"
    )]
    fn log(&self, record: &log::Record<'_>) {
        eprintln!("{LOG_LOGGER} {}", record.args());
    }

    fn flush(&self) {}
}

static STDERR_LOGGER: StderrLogger = StderrLogger;

/// A binary that runs no `App` — a migration runner — installing the kernel's
/// console from the settings, then trying a second time.
#[nest_rs_core::main]
#[expect(
    clippy::print_stderr,
    reason = "the child's stdout is the console under test; stderr is the protocol"
)]
async fn app_less_child() -> anyhow::Result<()> {
    let settings = LogSettings::from_env()?;
    let first = install_console(&settings);
    tracing::info!(target: FIXTURE_TARGET, step = 1, "{APP_LESS_LINE}");
    log::info!(target: FIXTURE_TARGET, "{LOG_LINE}");
    let second = install_console(&settings);
    eprintln!("{INSTALLED} first={first} second={second}");
    Ok(())
}

/// File [`LINES`] from tokio tasks, then answer a trivial future, and say on
/// stderr whether all of it finished.
#[expect(
    clippy::print_stderr,
    reason = "the child's stdout is the console under test; stderr is the protocol"
)]
async fn file_lines_nobody_reads() {
    let filed = tokio::time::timeout(Duration::from_secs(10), async {
        let tasks = Vec::from_fn(TASKS, |task| {
            tokio::spawn(async move {
                for line in 0..LINES / TASKS {
                    tracing::info!(target: FIXTURE_TARGET, task, line, "a line the console may drop");
                }
            })
        });
        for task in tasks {
            let _ = task.await;
        }
        tokio::time::timeout(Duration::from_secs(2), tokio::spawn(async {})).await
    })
    .await;
    match filed {
        Ok(Ok(_)) => eprintln!("{LOGGED}"),
        _ => eprintln!("{STALLED}"),
    }
}

/// Until the parent writes a line to the child's stdin.
async fn wait_for_release() {
    let _ = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new())).await;
}

#[expect(
    clippy::print_stdout,
    reason = "the child's stdout is the protocol its parent test reads"
)]
fn boot() {
    let booted = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime the boot runs on")
        .block_on(App::builder().module::<Bare>().build());
    match booted {
        Ok(_) => println!("{BOOTED}"),
        Err(error) => println!("{REFUSED}: {error:#}"),
    }
}

/// The ecosystem's filter variable, the one the console reads.
const RUST_LOG: &str = "RUST_LOG";

/// The three settings, each valid, with `overrides` written over them: each
/// named by its tail under the prefix, the filter by [`RUST_LOG`].
fn settings(overrides: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut set = vec![
        (RUST_LOG, "info"),
        (var::FORMAT, "text"),
        (var::SOURCE_LOCATION, "false"),
    ];
    for (tail, value) in overrides {
        if let Some(slot) = set.iter_mut().find(|(name, _)| name == tail) {
            slot.1 = value;
        }
    }
    set.into_iter()
        .map(|(name, value)| {
            let name = if name == RUST_LOG {
                name.to_owned()
            } else {
                EnvPrefix::var(name)
            };
            (name, value.to_owned())
        })
        .collect()
}

/// What the child's boot said under `overrides`.
fn booted_under(overrides: &[(&str, &str)]) -> String {
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "boot", &settings(overrides));
    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "the child ran: {printed:#?}");
    printed
        .into_iter()
        .find(|line| line.starts_with(BOOTED) || line.starts_with(REFUSED))
        .unwrap_or_else(|| panic!("the child said how its boot went"))
}

#[test]
fn every_setting_valid_boots() {
    assert_eq!(booted_under(&[]), BOOTED);
}

#[test]
fn a_log_format_that_does_not_parse_stops_the_boot_naming_the_variable_and_not_the_value() {
    let said = booted_under(&[(var::FORMAT, "jsno")]);

    assert!(said.starts_with(REFUSED), "{said}");
    assert!(said.contains(&EnvPrefix::var(var::FORMAT)), "{said}");
    assert!(said.contains("must be `text` or `json`"), "{said}");
    assert!(!said.contains("jsno"), "the value is never quoted: {said}");
}

#[test]
fn a_source_location_that_is_not_a_boolean_stops_the_boot_naming_the_variable() {
    let said = booted_under(&[(var::SOURCE_LOCATION, "ture")]);

    assert!(said.starts_with(REFUSED), "{said}");
    assert!(
        said.contains(&EnvPrefix::var(var::SOURCE_LOCATION)),
        "{said}"
    );
    assert!(!said.contains("ture"), "the value is never quoted: {said}");
}

#[test]
fn a_filter_that_does_not_parse_stops_the_boot_without_quoting_the_directive() {
    let said = booted_under(&[(RUST_LOG, "billing=notalevel")]);

    assert!(said.starts_with(REFUSED), "{said}");
    assert!(said.contains(RUST_LOG), "{said}");
    assert!(
        !said.contains("notalevel"),
        "the value is never quoted: {said}"
    );
    assert!(
        !said.contains("billing"),
        "the value is never quoted: {said}"
    );
}

/// Every setting valid, the lines as JSON.
fn console_env() -> Vec<(String, String)> {
    settings(&[(var::FORMAT, "json")])
}

#[test]
fn a_stdout_nobody_reads_holds_neither_the_app_nor_its_exit() {
    let mut child = ChildProcess::spawn_unread(CHILD_TEST, "stalled-exit", &console_env());

    let said = child.expect_stderr_line(CONSOLE_CHILD, Duration::from_secs(30));
    assert_eq!(
        said, LOGGED,
        "the tasks filed every line and the runtime answered"
    );
    let (code, _) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0));
    let stderr = child.stderr();
    assert!(
        abandoned(&stderr),
        "the exit says what it could not write: {stderr:#?}"
    );
}

/// What the child's console wrote, each line a JSON event: every other line
/// on its stdout is libtest's own.
fn console_events(printed: &[String]) -> Vec<serde_json::Value> {
    printed
        .iter()
        .filter(|line| {
            !(line.is_empty() || line.starts_with("running ") || line.starts_with("test "))
        })
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|_| panic!("every console line is a JSON event: {line:?}"))
        })
        .collect()
}

/// How many of `events` carry `message`.
fn saying(events: &[serde_json::Value], message: &str) -> usize {
    events
        .iter()
        .filter(|event| event["fields"]["message"] == message)
        .count()
}

/// Whether the child said on stderr that its exit stopped waiting on stdout.
fn abandoned(stderr: &[String]) -> bool {
    stderr
        .iter()
        .any(|line| line.starts_with("nestrs: the console's last lines were abandoned"))
}

/// The code and the console's lines of a `role` child that `meet` meets once its lines are filed.
/// An exit the machine held past its bound says so and proves nothing of it: another is asked.
fn exit_within_its_bound(
    role: &str,
    meet: impl Fn(&mut ChildProcess),
) -> (Option<i32>, Vec<serde_json::Value>) {
    for _ in 0..5 {
        let mut child = ChildProcess::spawn_unread(CHILD_TEST, role, &console_env());
        let said = child.expect_stderr_line(CONSOLE_CHILD, Duration::from_secs(30));
        assert_eq!(said, LOGGED);
        meet(&mut child);
        let (code, printed) = child.exit_within(Duration::from_secs(10));
        if !abandoned(&child.stderr()) {
            return (code, console_events(&printed));
        }
    }
    panic!("no exit of five wrote its lines within its bound");
}

/// Read `child`'s stdout again, well inside the bound its exit waits for it.
fn read_after_a_while(child: &mut ChildProcess) {
    std::thread::sleep(CONSOLE_FLUSH_TIMEOUT / 5);
    child.read_stdout();
}

#[test]
fn a_stdout_that_reads_again_within_the_bound_gets_every_line_the_full_queue_held() {
    let (code, events) = exit_within_its_bound("stalled-exit", read_after_a_while);

    assert_eq!(code, Some(0));
    let written = saying(&events, "a line the console may drop");
    assert!(
        written >= CONSOLE_QUEUE_LINES,
        "the queue was full, and every line it held was written: {written}"
    );
}

#[test]
fn every_line_still_queued_when_main_returns_is_written_before_the_process_exits() {
    let (code, events) = exit_within_its_bound("queued-exit", read_after_a_while);

    assert_eq!(code, Some(0));
    assert_eq!(saying(&events, "a line the exit writes"), QUEUED_LINES);
}

#[cfg(unix)]
#[test]
fn a_signal_exiting_at_once_writes_every_line_queued_before_it() {
    let (code, events) = exit_within_its_bound("queued-signal", |child| {
        child.signal("TERM");
        child.read_stdout();
    });

    assert_eq!(code, Some(143), "SIGTERM's code");
    assert_eq!(saying(&events, "a line the exit writes"), QUEUED_LINES);
    assert_eq!(
        saying(&events, EXITING),
        1,
        "the line it exits on, written too"
    );
}

#[test]
fn lines_dropped_while_stdout_stalled_are_counted_once_it_reads_again() {
    let mut child = ChildProcess::spawn_unread(CHILD_TEST, "stalled", &console_env());

    let said = child.expect_stderr_line(CONSOLE_CHILD, Duration::from_secs(30));
    assert_eq!(said, LOGGED);
    child.read_stdout();
    child.expect_line(DROPPED);
    child.release();
    let (code, printed) = child.exit_within(Duration::from_secs(10));

    assert_eq!(code, Some(0));
    let events = console_events(&printed);
    let reports: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["fields"]["message"] == DROPPED)
        .collect();
    assert_eq!(reports.len(), 1, "said once: {reports:#?}");
    let report = reports[0];
    assert_eq!(report["level"], "WARN", "{report}");
    assert_eq!(report["target"], nest_rs_core::target::APP, "{report}");
    let dropped = report["fields"]["dropped"].as_u64().unwrap_or_default();
    let written = saying(&events, "a line the console may drop");
    assert!(dropped > 0, "{report}");
    let filed = usize::try_from(dropped).unwrap_or(usize::MAX) + written;
    // A first report finds the queue still full where the writer took a while: it is dropped too.
    assert!(
        (LINES..=LINES + 1).contains(&filed),
        "every line filed was written or counted: {filed}"
    );
}

/// A binary with no `App` installs the kernel's console from its settings —
/// their format and source location honoured, not only their filter — and a
/// second install keeps the first.
#[test]
fn a_binary_with_no_app_installs_the_console_its_settings_describe() {
    let env = settings(&[(var::FORMAT, "json"), (var::SOURCE_LOCATION, "true")]);
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "app-less", &env);

    let said = child.expect_stderr_line(INSTALLED, Duration::from_secs(10));
    assert!(said.ends_with("first=true second=false"), "{said}");
    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    let events = console_events(&printed);
    let line = events
        .iter()
        .find(|event| event["fields"]["message"] == APP_LESS_LINE)
        .unwrap_or_else(|| panic!("the line reached the console as JSON: {events:#?}"));
    assert_eq!(line["target"], FIXTURE_TARGET, "{line}");
    assert_eq!(line["fields"]["step"], 1, "{line}");
    assert!(
        line["filename"]
            .as_str()
            .is_some_and(|file| file.ends_with("tests/integration/logging.rs")),
        "the source location is on the line: {line}"
    );
    assert_eq!(
        saying(&events, LOG_LINE),
        1,
        "a `log` record reaches the console: {events:#?}"
    );
}

/// A `log` logger set before the console keeps the `log` records, and the
/// console installed anyway is reported as installed, saying so once at `warn`.
#[test]
fn a_log_logger_set_before_the_console_keeps_its_records_and_the_console_is_installed() {
    let env = settings(&[(var::FORMAT, "json")]);
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "app-less-log-logger", &env);

    let said = child.expect_stderr_line(INSTALLED, Duration::from_secs(10));
    assert!(said.ends_with("first=true second=false"), "{said}");
    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    let events = console_events(&printed);
    assert_eq!(saying(&events, APP_LESS_LINE), 1, "{events:#?}");
    assert_eq!(saying(&events, LOG_LINE), 0, "{events:#?}");
    let kept = events
        .iter()
        .find(|event| event["fields"]["message"] == LOG_KEPT)
        .unwrap_or_else(|| panic!("the console says the `log` logger kept: {events:#?}"));
    assert_eq!(kept["level"], "WARN", "{kept}");
    assert!(
        kept["fields"]["error"]
            .as_str()
            .is_some_and(|error| !error.is_empty()),
        "{kept}"
    );
    let stderr = child.stderr();
    assert!(
        stderr
            .iter()
            .any(|line| line == &format!("{LOG_LOGGER} {LOG_LINE}")),
        "the `log` record reached the logger set first: {stderr:#?}"
    );
}

/// A filter the settings hold is the one the installed console applies.
#[test]
fn the_installed_console_applies_the_settings_filter() {
    let env = settings(&[(var::FORMAT, "json"), (RUST_LOG, "warn")]);
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "app-less", &env);

    child.expect_stderr_line(INSTALLED, Duration::from_secs(10));
    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    assert_eq!(
        saying(&console_events(&printed), APP_LESS_LINE),
        0,
        "an `info` line under `warn`: {printed:#?}"
    );
}

/// The console's filter is `RUST_LOG`: a set `<PREFIX>_LOG`, read by nothing
/// since 7.0, opens nothing, and is said once at `warn` naming `RUST_LOG`,
/// however many times the app boots.
#[test]
fn a_set_prefixed_log_opens_nothing_and_is_said_once_naming_rust_log() {
    let retired = EnvPrefix::var("LOG");
    let mut env = settings(&[(var::FORMAT, "json"), (RUST_LOG, "")]);
    env.push((retired.clone(), "debug".to_owned()));
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "retired-filter", &env);

    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    let events = console_events(&printed);
    assert_eq!(saying(&events, RETIRED_DEBUG), 0, "{events:#?}");
    let said: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["fields"]["message"] == RETIRED_SAID)
        .collect();
    assert_eq!(said.len(), 1, "said once: {events:#?}");
    assert_eq!(said[0]["level"], "WARN", "{}", said[0]);
    assert_eq!(said[0]["target"], nest_rs_core::target::APP, "{}", said[0]);
    assert_eq!(
        said[0]["fields"]["variable"],
        retired.as_str(),
        "{}",
        said[0]
    );
    assert_eq!(said[0]["fields"]["read_as"], RUST_LOG, "{}", said[0]);
}

/// What the console of a child running [`Filing`] beside it wrote, and what
/// the layer was told.
fn written_and_told() -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "filing-layer", &console_env());
    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    let told = child
        .stderr()
        .iter()
        .filter_map(|line| line.strip_prefix(BESIDE))
        .map(|told| serde_json::from_str(told).expect("the layer says JSON"))
        .collect();
    (console_events(&printed), told)
}

/// The one of `events` carrying `message`.
fn one_saying<'a>(events: &'a [serde_json::Value], message: &str) -> &'a serde_json::Value {
    let found: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["fields"]["message"] == message)
        .collect();
    assert_eq!(found.len(), 1, "{message}: {events:#?}");
    found[0]
}

/// A line a layer files while the console is handed another reaches the
/// console too, beside the one it was handed, and the layer itself.
#[test]
fn a_line_a_layer_files_while_another_is_written_is_written_and_told_too() {
    let (events, told) = written_and_told();
    one_saying(&events, FILING);
    one_saying(&events, FILED_INSIDE);
    one_saying(&told, FILED_INSIDE);
    let position = |message: &str| {
        events
            .iter()
            .position(|event| event["fields"]["message"] == message)
    };
    assert!(
        position(FILING) < position(FILED_INSIDE),
        "the layer is told an event the console wrote already: {events:#?}"
    );
}

/// The settings leave the source location off the console's lines, never off
/// what the layer is told.
#[test]
fn an_event_s_file_and_line_reach_the_layer_with_the_source_location_off() {
    let (events, told) = written_and_told();
    let written = one_saying(&events, FILING);
    assert!(written["filename"].is_null(), "{written}");
    let told = one_saying(&told, FILING);
    assert!(
        told["filename"]
            .as_str()
            .is_some_and(|file| file.ends_with("tests/integration/logging.rs")),
        "{told}"
    );
    assert!(told["line_number"].is_u64(), "{told}");
}

/// A record of the `log` crate reaches the layer under the bridge's own target,
/// the record's in `log.target`.
#[test]
fn a_log_record_reaches_the_layer_under_the_target_log_its_own_in_a_field() {
    let (_, told) = written_and_told();
    let told = one_saying(&told, LOG_LINE);
    assert_eq!(told["target"], "log", "{told}");
    assert_eq!(told["fields"]["log.target"], FIXTURE_TARGET, "{told}");
}

/// A line the console drops while its stdout is stalled is told to the layer
/// all the same.
#[test]
fn a_line_a_stalled_stdout_drops_is_told_to_the_layer() {
    let mut child = ChildProcess::spawn_unread(CHILD_TEST, "stalled-beside-layer", &console_env());

    let told = child.expect_stderr_line(BESIDE, Duration::from_secs(30));
    assert_eq!(told, format!("{BESIDE} told={LINES}"));
    child.read_stdout();
    child.expect_line(DROPPED);
    child.release();
    let (code, _) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0));
}

/// How often the kernel's hook said on stderr that [`Spawning`] panicked.
fn spawning_panics(child: &mut ChildProcess) -> usize {
    child
        .stderr()
        .iter()
        .filter(|line| line.starts_with("nestrs: panicked at ") && line.contains("no reactor"))
        .count()
}

/// A layer's panic never reaches the code filing the line, and is said on
/// stderr.
#[test]
fn a_layer_s_panic_leaves_the_thread_filing_the_line_running() {
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "panicking-layer", &console_env());

    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    let events = console_events(&printed);
    one_saying(&events, OUTSIDE);
    one_saying(&events, AFTERWARDS);
    assert_eq!(spawning_panics(&mut child), 1);
}

/// Nor does it end the thread writing the console, which files a line itself.
#[test]
fn a_layer_s_panic_leaves_the_console_writing() {
    let mut child =
        ChildProcess::spawn_unread(CHILD_TEST, "stalled-panicking-layer", &console_env());

    let said = child.expect_stderr_line(CONSOLE_CHILD, Duration::from_secs(30));
    assert_eq!(said, LOGGED);
    child.read_stdout();
    child.expect_line(DROPPED);
    child.release();
    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0));
    one_saying(&console_events(&printed), AFTERWARDS);
    assert!(spawning_panics(&mut child) > 0);
}

/// A layer beside the console hears what an app built afterwards files, and a
/// second install is refused, its layer told nothing.
#[test]
fn a_layer_beside_the_console_hears_the_app_and_a_second_is_refused() {
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "beside-layer", &console_env());

    let said = child.expect_stderr_line(BESIDE, Duration::from_secs(10));
    assert!(
        said.starts_with(&format!("{BESIDE} first=1 second=0")),
        "{said}"
    );
    assert!(
        said.contains("a global subscriber is already installed, and is kept"),
        "{said}"
    );
    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    assert_eq!(
        saying(&console_events(&printed), COUNTED),
        1,
        "{printed:#?}"
    );
}

/// A line a field's text files as the console writes that field reaches the
/// console, and so does the line carrying the field, nothing panicking.
#[test]
fn a_line_a_field_s_text_files_as_it_is_written_is_written_too() {
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "filing-field", &console_env());

    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    let events = console_events(&printed);
    assert_eq!(saying(&events, FILED_INSIDE), 1, "{events:#?}");
    let filing: Vec<&serde_json::Value> = events
        .iter()
        .filter(|event| event["fields"]["message"] == FILING)
        .collect();
    assert_eq!(filing.len(), 1, "{events:#?}");
    assert_eq!(filing[0]["fields"]["value"], "filed", "{}", filing[0]);
}

/// A second install is refused and changes nothing: the process's level is the
/// first console's, which still writes a line filed while it writes another.
#[test]
fn a_refused_install_leaves_the_first_console_writing_a_line_filed_inside_another() {
    let mut child = ChildProcess::spawn_with(CHILD_TEST, "refused-install", &console_env());

    let (code, printed) = child.exit_within(Duration::from_secs(10));
    assert_eq!(code, Some(0), "{printed:#?}");
    let events = console_events(&printed);
    assert_eq!(saying(&events, FILING), 1, "{events:#?}");
    assert_eq!(saying(&events, FILED_INSIDE), 1, "{events:#?}");
}
