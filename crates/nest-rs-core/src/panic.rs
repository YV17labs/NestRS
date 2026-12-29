//! A panic, said once and without its value: [`contain`] is how a unit of work
//! catches its own unwind, and the process hook `#[nest_rs::main]` installs
//! files every panic no unit contains.

use std::any::Any;
use std::backtrace::{Backtrace, BacktraceStatus};
use std::cell::Cell;
use std::collections::VecDeque;
use std::future::Future;
use std::panic::{AssertUnwindSafe, PanicHookInfo};
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll};

use crate::line_safe::LineSafe;
use crate::stderr_lines::write_stderr_line;

/// The field name a contained panic is logged under.
pub const FIELD: &str = "panic";

/// The field name where a panic happened (`file:line:col`) is logged under.
pub const LOCATION_FIELD: &str = "panic_location";

/// Best-effort message from a caught panic payload (`&str` or `String`), with
/// serde's sentences redacted ([`DecodeError::redact`](crate::DecodeError::redact)):
/// `.unwrap()` on a failed decode puts the value into the payload.
pub fn panic_message(payload: &(dyn Any + Send)) -> String {
    let message = payload
        .downcast_ref::<&'static str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("<non-string panic payload>");
    crate::DecodeError::redact(message, None).into_owned()
}

/// Run `fut`, catching its unwind; the process hook stays quiet for a panic
/// raised while it runs, since the unit that called this reports it. One
/// raised as it is dropped unfinished is the hook's to file, as is one `fut`
/// catches itself and does not raise again: no line of the unit's says it.
///
/// ```
/// # #[nest_rs_core::main]
/// # async fn main() {
/// let unwound = nest_rs_core::panic::contain(async { panic!("boom") }).await;
/// let payload = unwound.expect_err("it panicked");
/// nest_rs_core::contained_panic!(
///     target: "nest_rs::fixture",
///     payload.as_ref(),
///     "unit panicked — the next one runs",
/// );
/// # }
/// ```
pub fn contain<F: Future>(fut: F) -> impl Future<Output = Result<F::Output, Box<dyn Any + Send>>> {
    // Not an `async fn`: its state keeps the argument beside the future built
    // from it, so every contained unit would weigh twice its size.
    Contained {
        unit: fut,
        unwound: false,
    }
}

pin_project_lite::pin_project! {
    /// What [`contain`] returns. The unit is marked only while it is polled: a
    /// panic raised as it is dropped mid-flight — cancelled by a timeout or a
    /// `select!` — unwinds past no catch of its own, so the hook files it.
    /// Once the unit panicked it is never resumed, where it would panic again
    /// and be said twice.
    struct Contained<F> {
        #[pin]
        unit: F,
        unwound: bool,
    }
}

impl<F: Future> Future for Contained<F> {
    type Output = Result<F::Output, Box<dyn Any + Send>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        poll_contained(this.unit, this.unwound, cx)
    }
}

/// One poll of `unit` as [`contain`] polls it, `unwound` marking a unit that
/// panicked, for one held by the caller rather than by a [`contain`].
pub(crate) fn poll_contained<F: Future>(
    unit: Pin<&mut F>,
    unwound: &mut bool,
    cx: &mut Context<'_>,
) -> Poll<Result<F::Output, Box<dyn Any + Send>>> {
    assert!(
        !*unwound,
        "a contained unit was polled again after it panicked"
    );
    CONTAINED.sync_scope(Cell::new(Vec::new()), || {
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| unit.poll(cx)));
        let mut seen = CONTAINED.with(Cell::take);
        let polled = match polled {
            Ok(polled) => polled.map(Ok),
            Err(payload) => {
                *unwound = true;
                // The last panic raised with its message is the one that got here.
                let message = panic_message(payload.as_ref());
                if let Some(at) = seen.iter().rposition(|panic| panic.message == message) {
                    remember(payload.as_ref(), seen.remove(at));
                }
                Poll::Ready(Err(payload))
            }
        };
        seen.iter().for_each(unclaimed);
        polled
    })
}

tokio::task_local! {
    /// Set while a [`contain`]ed unit is polled, holding what the hook saw of
    /// each panic raised there: a task-local, so a task the unit spawns is
    /// outside it.
    static CONTAINED: Cell<Vec<Seen>>;
}

/// A contained panic, as the hook saw it.
struct Seen {
    message: String,
    location: String,
    /// Captured only when `RUST_BACKTRACE` asks, for a panic the unit catches
    /// itself and the hook therefore files after all.
    backtrace: Backtrace,
}

/// Log a contained panic: at `error`, on `target`, with the payload rendered by
/// [`panic_message`] under [`FIELD`], where it happened under
/// [`LOCATION_FIELD`] when the process hook saw it, then the seam's own fields.
///
/// ```
/// # const TARGET: &str = "nest_rs::fixture";
/// let payload = std::panic::catch_unwind(|| panic!("boom")).expect_err("it panics");
/// nest_rs_core::contained_panic!(
///     target: TARGET,
///     payload.as_ref(),
///     "listener panicked — dispatch continues",
///     listener = "notify",
/// );
/// ```
///
/// Pass `payload.as_ref()` or `&*payload`, never `&payload`: a `Box<dyn Any +
/// Send>` is itself `Any`, so a borrow of the box unsizes to the box and every
/// downcast misses.
#[macro_export]
macro_rules! contained_panic {
    (target: $target:expr, $payload:expr, $message:literal $(, $($field:tt)*)?) => {{
        let unwound = $crate::__private::unwound($payload);
        $crate::tracing::error!(
            target: $target,
            // `tracing` does not parse a `{ CONST }` field written first after `target:`.
            message = ::core::format_args!($message),
            { $crate::panic::FIELD } = %unwound.message,
            { $crate::panic::LOCATION_FIELD } = unwound.location.as_deref(),
            $($($field)*)?
        )
    }};
}

/// Hold tracing-core on its per-thread dispatch path for the rest of the
/// process, where a dispatch re-entered on one thread is answered with no
/// subscriber, when the subscriber set is the app's own, which no fence wraps.
/// Where it is fenced nothing is held, a second install refused beside it
/// included.
///
/// While no scoped dispatcher was ever set, tracing-core hands the global
/// subscriber out even inside its own dispatch: a layer holding a lock while it
/// records a field whose `Display` panics would deadlock in [`hook`]'s own
/// event. A fenced subscriber tells the hook where it is
/// ([`fenced::inside`](crate::fenced::inside)); any other gets one scoped
/// default, set on a thread that ends at once, which keeps the per-thread path
/// taken: the hook then finds no subscriber there and writes its stderr line,
/// and every line filed inside an event or a span's creation is discarded.
pub(crate) fn hold_dispatch_reentrance() {
    static HELD: std::sync::Once = std::sync::Once::new();
    if crate::fenced::installed() {
        return;
    }
    HELD.call_once(|| {
        let held = std::thread::Builder::new()
            .name("nestrs-dispatch".to_owned())
            .spawn(|| {
                // Dropping the guard would hand the fast path back.
                std::mem::forget(tracing::dispatcher::set_default(&tracing::Dispatch::none()));
            })
            .map(std::thread::JoinHandle::join);
        if !matches!(held, Ok(Ok(()))) {
            write_stderr_line(format_args!(
                "nestrs: the dispatch re-entrance guard could not be set; a panic raised inside \
                 a subscriber's own dispatch may deadlock the hook"
            ));
        }
    });
}

/// The panic hook `#[nest_rs::main]` installs: a panic raised while a
/// [`contain`]ed unit is polled is that unit's to file, and any other is one
/// `error` on [`APP`](crate::target::APP) — or one line on stderr while no
/// subscriber can take it. Never the payload unredacted.
pub(crate) fn hook(info: &PanicHookInfo<'_>) {
    let message = panic_message(info.payload());
    let location = info
        .location()
        .map_or_else(|| "<unknown>".to_owned(), ToString::to_string);
    let contained = CONTAINED.try_with(|_| ()).is_ok();
    match report(contained, subscribed()) {
        Report::ByTheUnit => {
            let seen = Seen {
                message,
                location,
                backtrace: Backtrace::capture(),
            };
            #[expect(
                clippy::let_underscore_must_use,
                reason = "`contained` above is this same lookup, which cannot fail between the two"
            )]
            let _ = CONTAINED.try_with(|slot| {
                let mut held = slot.take();
                held.push(seen);
                slot.set(held);
            });
        }
        Report::Event => unclaimed(&Seen {
            message,
            location,
            backtrace: Backtrace::capture(),
        }),
        Report::Stderr => {
            write_stderr_line(format_args!(
                "nestrs: panicked at {location}: {}",
                LineSafe(&message)
            ));
        }
    }
}

/// The hook's one event, for a panic no unit says.
fn unclaimed(seen: &Seen) {
    let thread = std::thread::current();
    let backtrace = (seen.backtrace.status() == BacktraceStatus::Captured)
        .then(|| tracing::field::display(&seen.backtrace));
    tracing::error!(
        target: crate::target::APP,
        thread = thread.name().unwrap_or("<unnamed>"),
        { FIELD } = %seen.message,
        { LOCATION_FIELD } = %seen.location,
        backtrace,
        "panicked where no unit of work contains it",
    );
}

/// Who says a panic.
#[derive(Debug, PartialEq, Eq)]
enum Report {
    /// The unit that contains it, through [`contained_panic!`](crate::contained_panic).
    ByTheUnit,
    /// The hook, as one event.
    Event,
    /// The hook, as one line on stderr: no event would reach anyone.
    Stderr,
}

fn report(contained: bool, subscribed: bool) -> Report {
    match (contained, subscribed) {
        (_, false) => Report::Stderr,
        (true, true) => Report::ByTheUnit,
        (false, true) => Report::Event,
    }
}

/// Whether an event emitted on this thread now reaches a subscriber: `false`
/// before one is installed — the process steps' stderr lines included, which
/// leave a panic to the hook's own line — and inside a fenced or a scoped
/// one's own dispatch.
pub(crate) fn subscribed() -> bool {
    !crate::fenced::inside()
        && !tracing::dispatcher::get_default(|dispatch| {
            dispatch.is::<tracing::subscriber::NoSubscriber>()
                || dispatch.is::<crate::stderr_lines::StderrLines>()
        })
}

/// How many contained panics keep where they happened; one a line never asks
/// about is forgotten past it.
const RECENT_PANICS: usize = 16;

/// Where recent contained panics happened, newest last, by their payload, for
/// the line that files one to say. Process-wide: a unit may file its line on
/// another thread than the one it panicked on, past an `.await` or across a
/// task, and a resumed payload keeps its box.
static RECENT: Mutex<VecDeque<Recent>> = Mutex::new(VecDeque::new());

struct Recent {
    payload: usize,
    message: String,
    location: String,
}

/// The address of `payload`'s box: two live panics never share one, so two
/// saying the same thing are told apart.
fn address(payload: &(dyn Any + Send)) -> usize {
    std::ptr::from_ref(payload).cast::<()>().addr()
}

fn remember(payload: &(dyn Any + Send), seen: Seen) {
    // A zero-sized payload's box has no address of its own.
    if size_of_val(payload) == 0 {
        return;
    }
    let payload = address(payload);
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    recent.retain(|panic| panic.payload != payload);
    if recent.len() == RECENT_PANICS {
        recent.pop_front();
    }
    recent.push_back(Recent {
        payload,
        message: seen.message,
        location: seen.location,
    });
}

/// Where the contained panic `payload` carries happened, forgotten once read.
fn recall(payload: &(dyn Any + Send), message: &str) -> Option<String> {
    let payload = address(payload);
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    let at = recent
        .iter()
        .rposition(|panic| panic.payload == payload && panic.message == message)?;
    recent.remove(at).map(|panic| panic.location)
}

pub(crate) mod __private {
    use std::any::Any;

    /// A contained panic, as its line says it.
    pub struct Unwound {
        /// [`panic_message`](super::panic_message)'s rendering.
        pub message: String,
        /// Where it happened, when the process hook saw it.
        pub location: Option<String>,
    }

    /// What [`contained_panic!`](crate::contained_panic) files for `payload`.
    pub fn unwound(payload: &(dyn Any + Send)) -> Unwound {
        let message = super::panic_message(payload);
        let location = super::recall(payload, &message);
        Unwound { message, location }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_the_two_shapes_panic_produces_and_names_the_third() {
        let literal: Box<dyn Any + Send> = Box::new("deliberate panic");
        assert_eq!(panic_message(literal.as_ref()), "deliberate panic");

        let formatted: Box<dyn Any + Send> = Box::new(format!("panic for {}", "boom"));
        assert_eq!(panic_message(formatted.as_ref()), "panic for boom");

        let opaque: Box<dyn Any + Send> = Box::new(42u8);
        assert_eq!(panic_message(opaque.as_ref()), "<non-string panic payload>");
    }

    #[test]
    fn a_panic_over_a_decode_failure_is_said_without_its_value() {
        let payload = std::panic::catch_unwind(|| {
            serde_json::from_str::<u64>(r#""sk_live_51HsecretTOKEN""#).unwrap()
        })
        .expect_err("a secret is not a number");
        let message = panic_message(payload.as_ref());
        assert!(!message.contains("sk_live"), "{message}");
        assert_eq!(
            message,
            "called `Result::unwrap()` on an `Err` value: Error(\"invalid type: a string, \
             expected u64\", line: 1, column: 24)"
        );
    }

    #[test]
    fn containing_a_unit_does_not_double_its_size() {
        let unit = async {
            let held = [0u8; 1024];
            std::future::ready(()).await;
            held.len()
        };
        let alone = std::mem::size_of_val(&unit);
        let contained = std::mem::size_of_val(&contain(unit));
        assert!(
            contained < alone + 64,
            "{contained} bytes to contain a {alone}-byte unit"
        );
    }

    #[tokio::test]
    async fn a_unit_that_panicked_is_never_resumed() {
        let polled = std::sync::atomic::AtomicUsize::new(0);
        let unit = std::future::poll_fn(|_| -> Poll<()> {
            polled.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            panic!("deliberate")
        });
        let mut contained = std::pin::pin!(contain(unit));
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(matches!(
            contained.as_mut().poll(&mut cx),
            Poll::Ready(Err(_))
        ));

        let again = std::panic::catch_unwind(AssertUnwindSafe(|| contained.as_mut().poll(&mut cx)));
        let refused = again.expect_err("a second poll is refused, not run");
        assert_eq!(
            panic_message(refused.as_ref()),
            "a contained unit was polled again after it panicked"
        );
        assert_eq!(
            polled.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the unit itself ran once: its panic is said once"
        );
    }

    #[test]
    fn a_panic_is_said_by_its_unit_by_the_hook_or_on_stderr_when_nothing_listens() {
        assert_eq!(report(true, true), Report::ByTheUnit);
        assert_eq!(report(false, true), Report::Event);
        assert_eq!(report(true, false), Report::Stderr);
        assert_eq!(report(false, false), Report::Stderr);
    }

    #[test]
    fn an_event_reaches_a_subscriber_only_once_one_is_installed() {
        assert!(!subscribed(), "no subscriber yet");
        tracing::subscriber::with_default(crate::stderr_lines::StderrLines, || {
            assert!(
                !subscribed(),
                "the process steps' stderr lines leave a panic to the hook"
            );
        });
        let _capture = nest_rs_testing::LogCapture::install();
        assert!(subscribed());
    }

    #[test]
    fn the_stderr_line_is_one_line() {
        assert_eq!(
            LineSafe("first\nsecond\tthird").to_string(),
            "first\\nsecond\\tthird"
        );
        assert_eq!(LineSafe("déjà vu").to_string(), "déjà vu");
    }

    fn payload(message: &str) -> Box<dyn Any + Send> {
        Box::new(message.to_owned())
    }

    fn seen(message: &str, location: &str) -> Seen {
        Seen {
            message: message.to_owned(),
            location: location.to_owned(),
            backtrace: Backtrace::disabled(),
        }
    }

    #[test]
    fn a_location_is_recalled_by_its_own_payload_and_only_once() {
        let first = payload("deliberate");
        let second = payload("deliberate");
        remember(first.as_ref(), seen("deliberate", "src/b.rs:2:2"));
        remember(second.as_ref(), seen("deliberate", "src/c.rs:3:3"));

        assert_eq!(
            recall(first.as_ref(), "deliberate").as_deref(),
            Some("src/b.rs:2:2")
        );
        assert_eq!(recall(first.as_ref(), "deliberate"), None);
        assert_eq!(
            recall(second.as_ref(), "deliberate").as_deref(),
            Some("src/c.rs:3:3")
        );
    }

    #[test]
    fn a_payload_that_says_something_else_recalls_nothing() {
        let unit = payload("deliberate");
        remember(unit.as_ref(), seen("deliberate", "src/b.rs:2:2"));
        assert_eq!(recall(unit.as_ref(), "another panic"), None);
    }

    #[test]
    fn a_zero_sized_payload_keeps_no_location() {
        let unit: Box<dyn Any + Send> = Box::new(());
        remember(
            unit.as_ref(),
            seen("<non-string panic payload>", "src/b.rs:2:2"),
        );
        assert_eq!(recall(unit.as_ref(), "<non-string panic payload>"), None);
    }

    #[test]
    fn only_the_most_recent_panics_keep_where_they_happened() {
        let oldest = payload("oldest");
        remember(oldest.as_ref(), seen("oldest", "src/old.rs:1:1"));
        let newer = Vec::from_fn(RECENT_PANICS, |_| payload("newer"));
        for unit in &newer {
            remember(unit.as_ref(), seen("newer", "src/new.rs:1:1"));
        }
        assert_eq!(recall(oldest.as_ref(), "oldest"), None);
    }
}
