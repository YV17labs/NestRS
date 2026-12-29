//! [`BesideConsole`], a `tracing` layer of an app's own beside the kernel's
//! console: told the events the console writes, and nothing else.

use std::panic::{AssertUnwindSafe, catch_unwind};

use tracing::field::FieldSet;
use tracing::metadata::Kind;
use tracing::subscriber::Interest;
use tracing::{Dispatch, Event, Metadata, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Layered, SubscriberExt as _};
use tracing_subscriber::{Layer, Registry};

use crate::logging::__private::is_bridged;
use crate::logging::EventSource;
use crate::said_errors::said_event;

/// `L` beside the console, on a registry of its own: it is told each event the
/// console writes, its error values said, and no span, whose fields hold what a
/// client addressed. What `L` refuses, `L` alone does not hear.
///
/// It answers no downcast into its own stack: its `Registry` would be found in
/// place of the process's, which alone holds the process's spans.
pub(crate) struct BesideConsole<L>(Layered<L, Registry>);

impl<L: Layer<Registry>> BesideConsole<L> {
    pub(crate) fn new(layer: L) -> Self {
        Self(Registry::default().with(layer))
    }

    /// Whether `L` takes `event`, by its filter or its `enabled`. The bridge
    /// files every `log` record under one callsite of its own, so a record is
    /// judged by the target it came with.
    fn enabled(&self, event: &Event<'_>) -> bool {
        let metadata = event.metadata();
        if !is_bridged(metadata.target(), metadata.name()) {
            return Subscriber::enabled(&self.0, metadata);
        }
        let source = EventSource::of(event, false);
        Subscriber::enabled(
            &self.0,
            &Metadata::new(
                metadata.name(),
                &source.target,
                *metadata.level(),
                None,
                None,
                None,
                FieldSet::new(&[], metadata.callsite()),
                Kind::EVENT,
            ),
        )
    }
}

/// A call into an app's layer, whose panic ends here: past it, it would end the
/// console's thread or the code filing the line, or poison tracing-core's lock.
fn contained(metadata: Option<&'static Metadata<'static>>, call: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(call)).is_err()
        && let Some(metadata) = metadata
    {
        // Refusing outright clears what the per-layer filters left undecided on
        // this thread, on which the next span opened panics.
        let refusing = Registry::default().with(LevelFilter::OFF);
        refusing.register_callsite(metadata);
        refusing.enabled(metadata);
    }
}

impl<S: Subscriber, L: Layer<Registry>> Layer<S> for BesideConsole<L> {
    fn on_register_dispatch(&self, subscriber: &Dispatch) {
        contained(None, || {
            Subscriber::on_register_dispatch(&self.0, subscriber);
        });
    }

    /// `L` is told of the callsite, and its interest kept from the process.
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if metadata.is_event() {
            contained(Some(metadata), || {
                Subscriber::register_callsite(&self.0, metadata);
            });
        }
        Interest::always()
    }

    // Said before `L` is asked: saying an error runs its `Display`, which may
    // file an event of its own between the ask and the event. `event_enabled` is
    // not asked: refusing there, one of two joined layers leaves the other's
    // filter undecided on this thread, and the next span opened panics.
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        contained(Some(event.metadata()), || {
            said_event(event, |event| {
                if self.enabled(event) {
                    Subscriber::event(&self.0, event);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fmt;
    use std::io;
    use std::sync::{Arc, Mutex, PoisonError};

    use tracing::Level;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::subscriber::with_default;
    use tracing_subscriber::filter::Targets;

    use super::*;

    const TARGET: &str = "fixture::beside";

    /// A layer keeping one string per call it is told of.
    #[derive(Clone, Default)]
    struct Told(Arc<Mutex<Vec<String>>>);

    impl Told {
        fn keep(&self, call: String) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(call);
        }

        fn all(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        /// What each `on_event` was handed.
        fn events(&self) -> Vec<String> {
            self.all()
                .iter()
                .filter_map(|call| call.strip_prefix("event ").map(str::to_owned))
                .collect()
        }
    }

    /// An event's level, then everything each error value it holds prints.
    struct Shown(String);

    impl Shown {
        fn of(event: &Event<'_>) -> String {
            let mut shown = Self(event.metadata().level().to_string());
            event.record(&mut shown);
            shown.0
        }
    }

    impl Visit for Shown {
        fn record_error(&mut self, _: &Field, value: &(dyn Error + 'static)) {
            self.0.push(' ');
            self.0.push_str(&nest_rs_testing::printed(value));
        }

        fn record_debug(&mut self, _: &Field, _: &dyn fmt::Debug) {}
    }

    impl<S: Subscriber> Layer<S> for Told {
        fn on_register_dispatch(&self, _: &Dispatch) {
            self.keep("dispatch".to_owned());
        }

        fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
            self.keep("callsite".to_owned());
            Interest::always()
        }

        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            self.keep(format!("event {}", Shown::of(event)));
        }

        fn on_new_span(&self, _: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
            self.keep("span opened".to_owned());
        }

        fn on_record(&self, _: &Id, _: &Record<'_>, _: Context<'_, S>) {
            self.keep("span recorded".to_owned());
        }

        fn on_enter(&self, _: &Id, _: Context<'_, S>) {
            self.keep("span entered".to_owned());
        }

        fn on_exit(&self, _: &Id, _: Context<'_, S>) {
            self.keep("span exited".to_owned());
        }

        fn on_close(&self, _: Id, _: Context<'_, S>) {
            self.keep("span closed".to_owned());
        }
    }

    #[derive(Debug, thiserror::Error)]
    #[error("the job failed")]
    struct JobFailed(#[source] serde_json::Error);

    #[test]
    fn an_error_value_reaches_the_layer_as_its_line_says_it() {
        let told = Told::default();
        with_default(
            Registry::default().with(BesideConsole::new(told.clone())),
            || {
                let failed = JobFailed(
                    serde_json::from_str::<u64>("\"sk_live_secret\"")
                        .expect_err("a string is no u64"),
                );
                tracing::warn!(target: TARGET, error = &failed as &(dyn Error + 'static));
            },
        );

        let all = told.all();
        let saying = all
            .iter()
            .filter(|call| call.contains("the job failed: invalid type: a string, expected u64"))
            .count();
        assert_eq!(saying, 1, "{all:#?}");
        assert!(
            !all.iter().any(|call| call.contains("sk_live_secret")),
            "{all:#?}"
        );
    }

    /// What a `fmt` layer beside the console writes.
    #[derive(Clone, Default)]
    struct Written(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Written {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_layer_is_told_each_event_and_no_span() {
        let (told, written) = (Told::default(), Written::default());
        let to = written.clone();
        let layer = told.clone().and_then(
            tracing_subscriber::fmt::layer::<Registry>()
                .json()
                .with_writer(move || to.clone()),
        );
        with_default(Registry::default().with(BesideConsole::new(layer)), || {
            let span = tracing::info_span!(target: TARGET, "http.request", url.path = tracing::field::Empty);
            span.record("url.path", "/posts/ada");
            span.in_scope(|| tracing::info!(target: TARGET, "creating post"));
        });

        assert_eq!(told.all(), ["dispatch", "callsite", "event INFO"]);
        let bytes = written.0.lock().unwrap_or_else(PoisonError::into_inner);
        let json = String::from_utf8_lossy(&bytes);
        assert!(json.contains("creating post"), "{json}");
        assert!(!json.contains("http.request"), "{json}");
        assert!(!json.contains("/posts/ada"), "{json}");
    }

    /// [`Told`], refusing in its own `enabled` what is under `ERROR`.
    struct RefusingTheCallsite(Told);

    impl<S: Subscriber> Layer<S> for RefusingTheCallsite {
        fn enabled(&self, metadata: &Metadata<'_>, _: Context<'_, S>) -> bool {
            *metadata.level() == Level::ERROR
        }

        fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
            self.0.on_event(event, ctx);
        }
    }

    type Refusing = fn(Told) -> Box<dyn Layer<Registry> + Send + Sync>;

    #[test]
    fn what_a_layer_refuses_it_alone_does_not_hear() {
        let refusals: [(&str, Refusing); 2] = [
            ("with_filter", |told| {
                Box::new(told.with_filter(LevelFilter::ERROR))
            }),
            ("enabled", |told| Box::new(RefusingTheCallsite(told))),
        ];
        for (way, refusing) in refusals {
            let (console, told) = (Told::default(), Told::default());
            let subscriber = Registry::default()
                .with(console.clone())
                .with(BesideConsole::new(refusing(told.clone())));
            with_default(subscriber, || {
                tracing::info!(target: TARGET, "a line");
                assert!(tracing::enabled!(target: TARGET, Level::INFO), "{way}");
                tracing::error!(target: TARGET, "a failure");
            });

            assert_eq!(console.events(), ["INFO", "ERROR"], "{way}");
            assert_eq!(told.events(), ["ERROR"], "{way}");
        }
    }

    /// A layer refusing every event in its `event_enabled`.
    struct Sampler;

    impl<S: Subscriber> Layer<S> for Sampler {
        fn event_enabled(&self, _: &Event<'_>, _: Context<'_, S>) -> bool {
            false
        }
    }

    #[test]
    fn a_layer_s_event_enabled_is_not_asked_and_the_next_span_opens() {
        let told = Told::default();
        let layer = Sampler.and_then(told.clone().with_filter(LevelFilter::ERROR));
        with_default(Registry::default().with(BesideConsole::new(layer)), || {
            tracing::info!(target: TARGET, "a line");
            tracing::info_span!(target: TARGET, "http.request").in_scope(|| {
                tracing::error!(target: TARGET, "a failure");
            });
        });

        assert_eq!(told.events(), ["ERROR"]);
    }

    /// Where a layer of an app's own panics.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Panicking {
        Dispatch,
        Callsite,
        Enabled,
        Event,
    }

    impl Panicking {
        fn at(self, at: Self) {
            assert!(self != at, "the layer panicked");
        }
    }

    impl<S: Subscriber> Layer<S> for Panicking {
        fn on_register_dispatch(&self, _: &Dispatch) {
            self.at(Self::Dispatch);
        }

        fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
            self.at(Self::Callsite);
            Interest::always()
        }

        fn enabled(&self, _: &Metadata<'_>, _: Context<'_, S>) -> bool {
            self.at(Self::Enabled);
            true
        }

        fn on_event(&self, _: &Event<'_>, _: Context<'_, S>) {
            self.at(Self::Event);
        }
    }

    /// Joined with a filtered layer, told what it takes unless the panic came
    /// first, its verdict on the event then never read.
    #[test]
    fn a_layer_s_panic_ends_there_and_the_next_span_opens() {
        for (panicking, heard) in [
            (Panicking::Dispatch, vec!["ERROR"]),
            (Panicking::Callsite, vec!["ERROR"]),
            (Panicking::Enabled, vec![]),
            (Panicking::Event, vec![]),
        ] {
            let (console, told) = (Told::default(), Told::default());
            let layer = panicking.and_then(told.clone().with_filter(LevelFilter::ERROR));
            let subscriber = Registry::default()
                .with(console.clone())
                .with(BesideConsole::new(layer));
            with_default(subscriber, || {
                tracing::info!(target: TARGET, "a line");
                tracing::info_span!(target: TARGET, "http.request").in_scope(|| {
                    tracing::error!(target: TARGET, "a failure");
                });
            });

            assert_eq!(console.events(), ["INFO", "ERROR"], "{panicking:?}");
            assert_eq!(told.events(), heard, "{panicking:?}");
        }
    }

    /// An error whose text files an `error` line.
    #[derive(Debug)]
    struct Filing;

    impl fmt::Display for Filing {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            tracing::error!(target: TARGET, "filed as the error is said");
            f.write_str("the job failed")
        }
    }

    impl Error for Filing {}

    /// Installed, since a scoped subscriber is handed no line filed inside
    /// another.
    #[test]
    fn an_error_value_is_said_before_the_layer_is_asked() {
        let told = Told::default();
        let layer = told.clone().with_filter(LevelFilter::ERROR);
        assert!(crate::logging::__private::install_global_subscriber(
            Registry::default().with(BesideConsole::new(layer))
        ));
        tracing::warn!(target: TARGET, error = &Filing as &(dyn Error + 'static));

        assert_eq!(told.events(), ["ERROR"]);
    }

    /// Two records filed as `tracing-log` files one.
    #[test]
    fn a_log_crates_record_is_judged_by_its_own_target() {
        let told = Told::default();
        let layer = told
            .clone()
            .with_filter(Targets::new().with_target("third_party", LevelFilter::WARN));
        with_default(Registry::default().with(BesideConsole::new(layer)), || {
            tracing::warn!(
                name: "log event",
                target: "log",
                { log.target = "third_party::client" },
                "connection reset",
            );
            tracing::error!(
                name: "log event",
                target: "log",
                { log.target = "another::client" },
                "connection refused",
            );
        });

        assert_eq!(told.events(), ["WARN"]);
    }
}
