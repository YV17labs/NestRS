//! [`Class`] — what an `Err` says of the dependency its call reached, read once
//! by [`read`] — and [`transient`], the one table of the statuses a retry may
//! cure, which a key left out reads an `Err` by and the middleware a response.
//!
//! The class is read nearest first: the problem the error says of itself
//! through its own `ToProblem`, where a decorated method's type tells it, then
//! each link of its chain as core's chain readers find it — an I/O error hiding
//! the error it holds but a reqwest error, read in its place as reqwest's
//! `SafeLink` reads one, and none beneath an opaque cause, which hands what it
//! keeps for the operator out said — a `Problem` by its status, and under the
//! `reqwest` feature a `ReqwestError` and a reqwest error by theirs — the first
//! that says one deciding. Under that feature, beneath the failure of a
//! client's middlewares — reqwest-middleware's error, and the cause a
//! `ReqwestError` holds of one — only a policy's refusal is read, its client's
//! own or one a middleware's own request met: a status or a problem there may
//! be another request's, a token fetch's, and says no class. A policy's refusal
//! unsent anywhere in that chain is read before any status: the `503` its error
//! hands on above it, through a `ToProblem` or beneath it, is that refusal's,
//! never the dependency's — even where the attempt's body met its dependency's
//! failure before passing such a refusal on, a limit the decision names. An
//! `Err` saying nothing has no class, and a key left out counts it a failure —
//! a client's refusal of a request for its middlewares' order among them. A
//! request reqwest refused to build sent nothing, and is read as a refusal
//! unsent is: before any status, and answered by a fallback left unfiltered.

use std::error::Error;
use std::time::Duration;

use nest_rs_core::__private::{MarkedProblem, beneath_a_boundary, link_as};
use nest_rs_core::Problem;

use crate::error::Unsent;

/// What an `Err` says of the dependency its call reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// The dependency failed in a way a retry may cure: a status [`transient`]
    /// names — the `503` of an inner policy's timeout among them, its
    /// dependency slow or its unit out of time.
    Transient,
    /// The dependency answered, and another attempt would answer it again: any
    /// other status.
    Answer,
    /// A call was refused unsent by a policy — an open breaker, a full
    /// bulkhead, a reached rate limit — so the dependency was sent nothing.
    Unsent,
}

/// What an `Err` says: its class, where anything says one, and the wait it
/// asks before a retry, the first one said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Reading {
    pub(crate) class: Option<Class>,
    pub(crate) asked: Option<Duration>,
}

impl Reading {
    /// Whether the `Err` read is its dependency failing, as a key left out
    /// counts it in the breaker and sends it again: a class a retry may cure,
    /// or none — an `Err` saying nothing stays a failure.
    pub(crate) const fn fails(self) -> bool {
        matches!(self.class, None | Some(Class::Transient))
    }

    /// Whether the `Err` read passes on a refusal unsent, no answer of its
    /// dependency: one forgives no failure a nested call owes its attempt.
    pub(crate) const fn unsent(self) -> bool {
        matches!(self.class, Some(Class::Unsent))
    }

    /// Whether a fallback whose `fallback_if` is left out answers in place of
    /// the `Err` read: any but its dependency's own answer.
    pub(crate) const fn falls_back(self) -> bool {
        !matches!(self.class, Some(Class::Answer))
    }
}

/// Whether an answer of `status` failed in a way a retry may cure — `408`,
/// `429`, `500`, `502`, `503` or `504`, and what RFC 9110 §15 has a client read
/// as a server's error: a `5xx` no registry names, as its class's `500`, and a
/// status past `599`, which it calls invalid; any other status is the
/// dependency's answer.
pub(crate) const fn transient(status: u16) -> bool {
    // `509` and `512` to `599` are the `5xx` IANA's registry leaves unassigned.
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504 | 509 | 512..)
}

/// The class `status` says.
const fn of_status(status: u16) -> Class {
    if transient(status) {
        Class::Transient
    } else {
        Class::Answer
    }
}

/// What `error` says, `said` being the problem it says of itself through its
/// own `ToProblem`, where a decorated method's type tells it: read once, on an
/// `Err` alone, each link read once.
pub(crate) fn read(error: &(dyn Error + 'static), said: Option<Problem>) -> Reading {
    let mut reading = Reading {
        class: said.as_ref().map(|problem| of_status(problem.status())),
        asked: said.as_ref().and_then(waited),
    };
    let mut link = Some(error);
    while let Some(current) = link {
        let (class, asked, beneath) = step(current);
        reading.asked = reading.asked.or(asked);
        if class == Some(Class::Unsent) {
            reading.class = class;
            return reading;
        }
        reading.class = reading.class.or(class);
        link = beneath;
    }
    reading
}

/// The wait `problem` asks, in whole seconds.
fn waited(problem: &Problem) -> Option<Duration> {
    problem
        .retry_after()
        .map(|seconds| Duration::from_secs(seconds.into()))
}

/// What one link says, a class and a wait, each where it says one, and the
/// link beneath it.
fn step<'e>(link: &'e (dyn Error + 'static)) -> Step<'e> {
    if let Some(problem) = link_as::<Problem>(link) {
        let unsent = link_as::<MarkedProblem>(link).is_some_and(MarkedProblem::is::<Unsent>);
        let class = if unsent {
            Class::Unsent
        } else {
            of_status(problem.status())
        };
        return (Some(class), waited(problem), link.source());
    }
    if let Some(held) = held_reqwest(link) {
        return (None, None, Some(held));
    }
    // Before the boundary, which claims reqwest-middleware's error: one holding a request
    // never built is read there.
    #[cfg(feature = "reqwest")]
    if let Some(stepped) = step_reqwest(link) {
        return stepped;
    }
    if let Some(beneath) = beneath_a_boundary(link) {
        return (None, None, beneath);
    }
    (None, None, link.source())
}

/// The reqwest error an I/O error `link` holds — reqwest's own, a
/// `ReqwestError`, reqwest-middleware's — read as the link beneath it, as a
/// reader over a body's stream makes of one and reqwest's `SafeLink` reads it:
/// the I/O error's `source()` is the held error's own. An I/O error it holds is
/// read through, at any depth. Any other error it holds stays hidden, as core's
/// chain readers find it.
#[cfg(feature = "reqwest")]
fn held_reqwest<'e>(link: &'e (dyn Error + 'static)) -> Option<&'e (dyn Error + 'static)> {
    let mut held: &(dyn Error + 'static) = link_as::<std::io::Error>(link)?.get_ref()?;
    while let Some(inner) = link_as::<std::io::Error>(held).and_then(std::io::Error::get_ref) {
        held = inner;
    }
    let reqwest = link_as::<nest_rs_reqwest::ReqwestError>(held).is_some()
        || link_as::<reqwest::Error>(held).is_some()
        || link_as::<reqwest_middleware::Error>(held).is_some();
    reqwest.then_some(held)
}

/// No reqwest error to read inside an I/O error without the `reqwest` feature.
#[cfg(not(feature = "reqwest"))]
const fn held_reqwest<'e>(_: &'e (dyn Error + 'static)) -> Option<&'e (dyn Error + 'static)> {
    None
}

/// A link's class, its wait, and the link beneath it.
type Step<'e> = (
    Option<Class>,
    Option<Duration>,
    Option<&'e (dyn Error + 'static)>,
);

/// [`step`] over the links of reqwest's crates: a `ReqwestError` by its status
/// and the wait it kept, whose cause hands out nothing beneath it but a
/// refusal, and a reqwest error by its status. A request reqwest refused to
/// build — a header value or a URL a client's input made — sent its dependency
/// nothing and is read unsent, so that input opens no breaker: bare, in a
/// `ReqwestError`, or in reqwest-middleware's error, whose client's request or a
/// middleware's own failed to build, neither reaching the dependency. `None`
/// for any other link: reqwest-middleware's error is a boundary core's readers
/// know, beneath which only the refusal the error it holds carries is read.
#[cfg(feature = "reqwest")]
fn step_reqwest<'e>(link: &'e (dyn Error + 'static)) -> Option<Step<'e>> {
    const UNBUILT: Step<'static> = (Some(Class::Unsent), None, None);
    let class = |status: reqwest::StatusCode| of_status(status.as_u16());
    if let Some(failed) = link_as::<nest_rs_reqwest::ReqwestError>(link) {
        if failed.is_builder() {
            return Some(UNBUILT);
        }
        return Some((
            failed.status().map(class),
            failed.retry_after(),
            failed.source(),
        ));
    }
    if let Some(failed) = link_as::<reqwest::Error>(link) {
        if failed.is_builder() {
            return Some(UNBUILT);
        }
        return Some((failed.status().map(class), None, failed.source()));
    }
    match link_as::<reqwest_middleware::Error>(link)? {
        reqwest_middleware::Error::Reqwest(failed) if failed.is_builder() => Some(UNBUILT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::sync::Arc;

    use nest_rs_core::__private::OpaqueCause;
    use nest_rs_core::code;

    use super::*;
    use crate::error::{ResilienceError, ResilienceRefusal};

    /// An error saying nothing of itself, holding `cause` as its source.
    #[derive(Debug, thiserror::Error)]
    #[error("the call failed")]
    struct Holding(#[source] Option<Box<dyn Error + Send + Sync>>);

    /// An error saying nothing, nor holding anything.
    fn mute() -> Holding {
        Holding(None)
    }

    fn holding(cause: impl Error + Send + Sync + 'static) -> Holding {
        Holding(Some(Box::new(cause)))
    }

    fn problem(status: u16) -> Problem {
        Problem::new(status, code::UNAVAILABLE)
    }

    /// The refusal unsent of a policy, as the error of a call it refused.
    fn unsent() -> ResilienceError<Holding> {
        ResilienceError::refused(
            ResilienceRefusal::Open {
                retry_after: Duration::from_secs(30),
            },
            "partner",
        )
    }

    /// The table is the six statuses a retry may cure, and what RFC 9110 has a
    /// client read as a server's error: a `5xx` no registry names, as its
    /// class's `500`, and every status past `599`. A `5xx` the registry names
    /// keeps its meaning.
    #[test]
    fn a_retry_may_cure_the_six_and_what_rfc_9110_reads_as_a_servers_error() {
        let cured: Vec<u16> = (100..=599).filter(|&status| transient(status)).collect();
        let unassigned = std::iter::once(509).chain(512..=599);
        let table: Vec<u16> = [408, 429, 500, 502, 503, 504]
            .into_iter()
            .chain(unassigned)
            .collect();
        assert_eq!(cured, table);
        assert!((600..=999).all(transient));
        assert!(
            ![501, 505, 506, 507, 508, 510, 511]
                .into_iter()
                .any(transient)
        );
    }

    /// An `Err` saying nothing has no class, and stays a failure; an answer
    /// fails nothing and has no fallback answer in its place; every other
    /// class is answered by one.
    #[test]
    fn an_err_saying_nothing_is_a_failure_and_an_answer_is_none() {
        let nothing = read(&mute(), None);
        assert_eq!(nothing, Reading::default());
        assert!(nothing.fails() && nothing.falls_back());
        let answer = read(&holding(problem(404)), None);
        assert_eq!(answer.class, Some(Class::Answer));
        assert!(!answer.fails() && !answer.falls_back());
        let transient = read(&holding(problem(503)), None);
        assert!(transient.fails() && transient.falls_back());
        let unsent = read(&unsent(), None);
        assert_eq!(unsent.class, Some(Class::Unsent));
        assert!(!unsent.fails() && unsent.falls_back());
    }

    /// What the error says of itself is read first, then each link down: the
    /// first that says a class decides, and the wait is the first one said.
    #[test]
    fn the_nearest_class_decides_and_the_first_wait_is_waited() {
        let deep = holding(holding(problem(429).with_retry_after(7)));
        assert_eq!(
            read(&deep, None),
            Reading {
                class: Some(Class::Transient),
                asked: Some(Duration::from_secs(7)),
            }
        );
        assert_eq!(
            read(&deep, Some(Problem::new(404, code::NOT_FOUND))),
            Reading {
                class: Some(Class::Answer),
                asked: Some(Duration::from_secs(7)),
            },
            "its own problem first, the wait still the one asked"
        );
        assert_eq!(
            read(&mute(), Some(problem(503).with_retry_after(2))).asked,
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            read(&deep, Some(problem(503).with_retry_after(2))),
            Reading {
                class: Some(Class::Transient),
                asked: Some(Duration::from_secs(2)),
            },
            "two waits said: the error's own first"
        );
    }

    /// A refusal unsent anywhere in the chain beats any class: the `503` its
    /// error hands on through its own `ToProblem` is that refusal's.
    #[test]
    fn a_refusal_unsent_beats_the_503_its_error_hands_on() {
        let passed_on = holding(unsent());
        let said = unsent().to_problem_said();
        assert_eq!(read(&passed_on, said).class, Some(Class::Unsent));
        assert_eq!(read(&passed_on, None).class, Some(Class::Unsent));
        let cut: ResilienceError<Holding> = ResilienceError::refused(
            ResilienceRefusal::TimedOut {
                timeout: Duration::from_secs(1),
            },
            "partner",
        );
        assert_eq!(
            read(&holding(cut), None).class,
            Some(Class::Transient),
            "an attempt given up was sent, to a dependency that was slow"
        );
        let once_sent: ResilienceError<Holding> = ResilienceError::refused_once_sent(
            ResilienceRefusal::Open {
                retry_after: Duration::from_secs(30),
            },
            "partner",
        );
        assert_eq!(
            read(&holding(once_sent), None).class,
            Some(Class::Transient),
            "a retry refused once its call was sent: its dependency was reached"
        );
        let out_of_time: ResilienceError<Holding> =
            ResilienceError::refused(ResilienceRefusal::OUT_OF_TIME, "partner");
        assert_eq!(
            read(&holding(out_of_time), None).class,
            Some(Class::Transient),
            "a call its unit had no time left to send is a timeout too, as an attempt cut \
             at that deadline is"
        );
    }

    /// An I/O error hides the error it holds, as core's chain readers find it —
    /// its `source()` is that error's own — so a problem it holds says no class
    /// and no wait, as no edge answers it, while a refusal beneath the error it
    /// holds is read; one holding none says nothing. A reqwest error it holds is
    /// read in its place (`a_reqwest_error_is_read_by_its_status_through_…`).
    #[test]
    fn an_io_error_hides_the_error_it_holds_as_cores_readers_find_it() {
        let held = |cause: Box<dyn Error + Send + Sync>| holding(std::io::Error::other(cause));
        let hidden = held(Box::new(problem(429).with_retry_after(5)));
        assert_eq!(read(&hidden, None), Reading::default());
        assert_eq!(
            nest_rs_core::__private::find_in_chain::<Problem>(&hidden),
            None
        );
        assert_eq!(
            read(&held(Box::new(problem(404))), None),
            Reading::default()
        );
        assert_eq!(
            read(&held(Box::new(unsent())), None).class,
            Some(Class::Unsent)
        );
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        assert_eq!(read(&holding(reset), None), Reading::default());
    }

    /// An error naming the pointer it holds as its source, as `#[source]`
    /// makes of an `Arc` field: the pointer is the link it hands out.
    #[derive(Debug)]
    struct Pointing<P>(P);

    impl<P> std::fmt::Display for Pointing<P> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("the call failed")
        }
    }

    impl<P: Error + 'static> Error for Pointing<P> {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    /// An error naming an anyhow error as its source, which hands out the
    /// error it holds.
    #[derive(Debug, thiserror::Error)]
    #[error("the call failed")]
    struct Wrapping(#[source] anyhow::Error);

    /// A link a pointer or an anyhow error hands out is read as the error it
    /// holds: an `Arc` of a problem, an `Arc<dyn Error>` holding a refusal,
    /// and an anyhow error holding either.
    #[test]
    fn a_class_is_read_through_the_pointer_or_the_anyhow_error_holding_it() {
        let shared = Pointing(Arc::new(problem(404)));
        assert_eq!(read(&shared, None).class, Some(Class::Answer));
        let erased: Arc<dyn Error + Send + Sync> = Arc::new(unsent());
        assert_eq!(read(&Pointing(erased), None).class, Some(Class::Unsent));
        let wrapped = Wrapping(anyhow::Error::new(unsent()));
        assert_eq!(read(&wrapped, None).class, Some(Class::Unsent));
        let wrapped = Wrapping(anyhow::Error::new(problem(503).with_retry_after(4)));
        assert_eq!(
            read(&wrapped, None),
            Reading {
                class: Some(Class::Transient),
                asked: Some(Duration::from_secs(4)),
            }
        );
    }

    /// An anyhow error boxed by `boxed_error` keeps each link as the type it
    /// is, so its class is read; boxed by anyhow's own `.into()`, a wrapper
    /// whose `source()` skips the error it holds says none, a failure.
    #[test]
    fn an_anyhow_error_boxed_by_boxed_error_keeps_its_class() {
        let missing = || anyhow::Error::new(problem(404));
        let kept = Holding(Some(nest_rs_core::boxed_error(missing())));
        assert_eq!(read(&kept, None).class, Some(Class::Answer));
        let hidden = Holding(Some(missing().into()));
        assert_eq!(read(&hidden, None), Reading::default());
    }

    /// Beneath an opaque cause is the operator's: no class is read there.
    #[test]
    fn nothing_beneath_an_opaque_cause_is_read() {
        let hidden = holding(OpaqueCause::new(
            "the ledger failed",
            Some(Arc::new(problem(404))),
        ));
        assert_eq!(read(&hidden, None), Reading::default());
    }

    /// A request reqwest refused to build — a header value a client's input
    /// made — sent its dependency nothing: read unsent, bare, in a
    /// `ReqwestError`, beneath reqwest-middleware's error and held by an error
    /// of the app's own, so that input opens no breaker.
    #[cfg(feature = "reqwest")]
    #[test]
    fn a_request_reqwest_refused_to_build_is_read_unsent() {
        let client = reqwest::Client::new();
        let unbuilt = || {
            client
                .get("https://upstream.example/")
                .header("x-tenant", "a\nb")
                .build()
                .expect_err("a header value reqwest refuses")
        };
        assert!(unbuilt().is_builder());
        assert!(read(&unbuilt(), None).unsent(), "bare");
        assert!(read(&holding(unbuilt()), None).unsent(), "held");
        let kept = nest_rs_reqwest::ReqwestError::from(unbuilt());
        assert!(kept.is_builder());
        assert!(read(&kept, None).unsent(), "a ReqwestError");
        let sent = reqwest_middleware::Error::Reqwest(unbuilt());
        assert!(
            read(&sent, None).unsent(),
            "beneath reqwest-middleware's error"
        );
        let kept =
            nest_rs_reqwest::ReqwestError::from(reqwest_middleware::Error::Reqwest(unbuilt()));
        assert!(kept.is_builder());
        assert!(read(&kept, None).unsent(), "a ReqwestError made of one");
        let other =
            nest_rs_reqwest::ReqwestError::from(reqwest_middleware::Error::middleware(mute()));
        assert!(
            !other.is_builder() && !read(&other, None).unsent(),
            "a middleware's own failure"
        );
    }

    /// Of reqwest's links: a status error by its status, and a `ReqwestError`
    /// by its status and its wait; beneath reqwest-middleware's error, whose
    /// `source()` skips the one it holds, and the cause a `ReqwestError` keeps
    /// of it, a refusal of the policy on its client alone.
    #[cfg(feature = "reqwest")]
    #[test]
    fn a_reqwest_error_is_read_by_its_status_through_the_errors_that_hide_it() {
        use nest_rs_reqwest::ReqwestError;

        let answered = |status: u16, retry_after: Option<&str>| -> reqwest::Response {
            let mut answer = http::Response::builder().status(status);
            if let Some(asked) = retry_after {
                answer = answer.header(reqwest::header::RETRY_AFTER, asked);
            }
            answer.body("").expect("an answer").into()
        };
        let status = |status: u16| {
            answered(status, None)
                .error_for_status()
                .expect_err("an error")
        };

        assert_eq!(read(&holding(status(404)), None).class, Some(Class::Answer));
        assert_eq!(
            read(&holding(status(502)), None).class,
            Some(Class::Transient)
        );
        assert_eq!(
            read(&ReqwestError::from(status(404)), None).class,
            Some(Class::Answer)
        );
        let asked = ReqwestError::for_status(answered(429, Some("3"))).expect_err("a 429");
        assert_eq!(
            read(&holding(asked), None),
            Reading {
                class: Some(Class::Transient),
                asked: Some(Duration::from_secs(3)),
            }
        );

        let behind = |code: u16| Pointing(Arc::new(status(code)));
        assert_eq!(read(&behind(404), None).class, Some(Class::Answer));
        let kept = Pointing(Arc::new(ReqwestError::from(status(404))));
        assert_eq!(read(&kept, None).class, Some(Class::Answer));
        let wrapped = Wrapping(anyhow::Error::new(ReqwestError::from(status(503))));
        assert_eq!(read(&wrapped, None).class, Some(Class::Transient));
        let streamed = holding(std::io::Error::other(status(404)));
        assert_eq!(read(&streamed, None).class, Some(Class::Answer));
        let streamed = holding(std::io::Error::other(ReqwestError::from(status(503))));
        assert_eq!(read(&streamed, None).class, Some(Class::Transient));
        let rewrapped = |held: Box<dyn Error + Send + Sync>| {
            holding(std::io::Error::other(std::io::Error::other(held)))
        };
        let streamed = rewrapped(Box::new(ReqwestError::from(status(404))));
        assert_eq!(read(&streamed, None).class, Some(Class::Answer));
        let streamed = rewrapped(Box::new(status(503)));
        assert_eq!(read(&streamed, None).class, Some(Class::Transient));
        assert_eq!(
            read(&rewrapped(Box::new(problem(404))), None),
            Reading::default()
        );

        let refused = || {
            reqwest_middleware::Error::middleware(ResilienceError::<Infallible>::refused(
                ResilienceRefusal::Full,
                "partner",
            ))
        };
        assert_eq!(read(&holding(refused()), None).class, Some(Class::Unsent));
        let kept = ReqwestError::from(refused());
        let said = kept.to_problem_said();
        assert_eq!(read(&kept, said).class, Some(Class::Unsent));
    }

    /// Beneath the failure of a client's middlewares a status or a problem may
    /// be another request's — a token fetch a middleware sent with `?`, a
    /// problem it answered of its own — so it says no class, bare or in the
    /// cause a `ReqwestError` keeps: a failure, never the dependency's answer.
    #[cfg(feature = "reqwest")]
    #[test]
    fn beneath_a_middlewares_failure_no_status_and_no_problem_say_a_class() {
        use nest_rs_reqwest::ReqwestError;

        let status = |status: u16| {
            let answer = http::Response::builder().status(status).body("");
            reqwest::Response::from(answer.expect("an answer"))
                .error_for_status()
                .expect_err("an error")
        };
        let problem =
            || reqwest_middleware::Error::middleware(Problem::new(401, code::UNAUTHENTICATED));
        for answer in [404, 401, 502] {
            let fetched = || reqwest_middleware::Error::Reqwest(status(answer));
            assert_eq!(
                read(&holding(fetched()), None),
                Reading::default(),
                "{answer}"
            );
            let kept = ReqwestError::from(fetched());
            assert_eq!(read(&kept, None), Reading::default(), "{answer}");
        }
        assert_eq!(read(&holding(problem()), None), Reading::default());
        let kept = ReqwestError::from(problem());
        let reading = read(&kept, None);
        assert_eq!(reading, Reading::default());
        assert!(reading.fails() && reading.falls_back());
    }

    /// A body failing with the error it holds at its first read, as one the
    /// client's own policy cut fails.
    #[cfg(feature = "reqwest")]
    struct CutBody(Option<ResilienceError<Infallible>>);

    #[cfg(feature = "reqwest")]
    impl http_body::Body for CutBody {
        type Data = &'static [u8];
        type Error = ResilienceError<Infallible>;

        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
            std::task::Poll::Ready(self.0.take().map(Err))
        }
    }

    /// An inner `TimedOut` reaching the method inside a `ReqwestError` — the
    /// client's own policy giving the request up, or cutting its body — stays
    /// a failure of the dependency's, counted and sent again.
    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn an_inner_timeout_inside_a_reqwest_error_stays_a_failure() {
        use nest_rs_reqwest::ReqwestError;

        let cut = || {
            ResilienceError::<Infallible>::refused(
                ResilienceRefusal::TimedOut {
                    timeout: Duration::from_secs(2),
                },
                "partner",
            )
        };
        let given_up = ReqwestError::from(reqwest_middleware::Error::middleware(cut()));
        assert_eq!(read(&given_up, None).class, Some(Class::Transient));
        let answer: reqwest::Response =
            http::Response::new(reqwest::Body::wrap(CutBody(Some(cut())))).into();
        let read_cut = answer.text().await.expect_err("its body was cut");
        let kept = ReqwestError::from(read_cut);
        assert_eq!(read(&kept, None).class, Some(Class::Transient));
    }

    /// The refusal read beneath a failure of the client's middlewares is a
    /// link beneath it: a refusal's problem that is that failure itself says no
    /// class, a failure, bare as in a `ReqwestError` made of it.
    #[cfg(feature = "reqwest")]
    #[test]
    fn a_refusal_that_is_the_middlewares_own_failure_says_no_class() {
        let marked = || MarkedProblem::new::<Unsent>(problem(503));
        let raw = reqwest_middleware::Error::middleware(marked());
        assert_eq!(read(&holding(raw), None), Reading::default());
        let kept =
            nest_rs_reqwest::ReqwestError::from(reqwest_middleware::Error::middleware(marked()));
        assert_eq!(read(&kept, None), Reading::default());
    }

    /// A request its client refused, `ResilienceMiddleware` added after
    /// `ReqwestMiddleware`, says no class: a failure, so the breaker around it
    /// opens and its `warn` names the order to fix, where read as unsent a
    /// fallback would answer every request and no line above `debug` say why.
    #[cfg(feature = "reqwest")]
    #[test]
    fn a_request_a_misordered_client_refused_says_no_class() {
        let refused = || reqwest_middleware::Error::middleware(crate::middleware::TracedOutside);
        assert_eq!(read(&holding(refused()), None), Reading::default());
        let kept = nest_rs_reqwest::ReqwestError::from(refused());
        assert!(read(&kept, None).fails());
    }

    /// `#[error(transparent)]` hands on the `source()` of the error it wraps,
    /// never that error: a `Problem` it wraps says no class, a failure, and a
    /// refusal is still read, its marked problem the link beneath.
    #[test]
    fn a_transparent_wrapper_hides_a_problem_and_shows_a_refusal() {
        #[derive(Debug, thiserror::Error)]
        #[error(transparent)]
        struct OverProblem(Problem);

        #[derive(Debug, thiserror::Error)]
        #[error(transparent)]
        struct OverRefusal(ResilienceError<Holding>);

        assert_eq!(read(&OverProblem(problem(404)), None), Reading::default());
        assert_eq!(
            read(&holding(OverProblem(problem(503))), None),
            Reading::default()
        );
        assert_eq!(
            read(&OverRefusal(unsent()), None).class,
            Some(Class::Unsent)
        );
        assert_eq!(
            read(&holding(OverRefusal(unsent())), None).class,
            Some(Class::Unsent)
        );
    }

    /// Over a `ReqwestError`, `#[error(transparent)]` hides its status, a
    /// refusal its cause hands out still read; over reqwest-middleware's error
    /// it hides that error's own link, so the boundary beneath goes unread: a
    /// token fetch's `401` a middleware passed on with `?` reads as an answer.
    #[cfg(feature = "reqwest")]
    #[test]
    fn a_transparent_wrapper_hides_a_status_and_a_middlewares_boundary() {
        use nest_rs_reqwest::ReqwestError;

        #[derive(Debug, thiserror::Error)]
        #[error(transparent)]
        struct OverReqwest(ReqwestError);

        #[derive(Debug, thiserror::Error)]
        #[error(transparent)]
        struct OverMiddleware(reqwest_middleware::Error);

        let answer = http::Response::builder().status(404).body("");
        let missing = ReqwestError::for_status(answer.expect("an answer").into());
        let missing = OverReqwest(missing.expect_err("a 404"));
        assert_eq!(read(&missing, None), Reading::default());

        let refused = ReqwestError::from(reqwest_middleware::Error::middleware(ResilienceError::<
            Infallible,
        >::refused(
            ResilienceRefusal::Full,
            "partner",
        )));
        assert_eq!(read(&OverReqwest(refused), None).class, Some(Class::Unsent));

        let token = anyhow::Error::new(Problem::new(401, code::UNAUTHENTICATED))
            .context("fetching the token");
        let over = OverMiddleware(reqwest_middleware::Error::Middleware(token));
        assert_eq!(read(&over, None).class, Some(Class::Answer));
    }

    /// What an error's own `ToProblem` says, as a decorated method reads it.
    trait ToProblemSaid {
        fn to_problem_said(&self) -> Option<Problem>;
    }

    impl<E: nest_rs_core::ToProblem> ToProblemSaid for E {
        fn to_problem_said(&self) -> Option<Problem> {
            self.to_problem()
        }
    }

    impl nest_rs_core::ToProblem for Holding {
        fn to_problem(&self) -> Option<Problem> {
            None
        }
    }
}
