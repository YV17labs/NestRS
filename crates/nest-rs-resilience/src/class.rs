//! [`Class`] — what an `Err` says of the dependency its call reached, read once
//! by [`read`] — and [`transient`], the one table of the statuses a retry may
//! cure, which a key left out reads an `Err` by and the middleware a response.
//!
//! The order a class is read in, and what each counts for, is
//! [`#[resilient]`](macro@crate::resilient)'s rule, which [`Reading`] answers.
//! Here is how a link is found ([`step`]): as core's chain readers find it,
//! nothing beneath an opaque cause and beneath a boundary the one link it hands
//! on, but for an I/O error, read as a header refused or an error of reqwest's
//! crates it holds; and an error of reqwest's crates is read as
//! `nest-rs-reqwest` reads its own request, the reading a `ReqwestError` built
//! off it keeps.

use std::error::Error;
use std::time::Duration;

use nest_rs_core::__private::{
    MarkedProblem, beneath_a_boundary, header_refused, held_by_io, link_as,
};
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
    /// The call's own request was never built: `http` refused a header of it,
    /// whoever converted it, so the dependency was sent nothing and no retry
    /// would build it.
    Unbuilt,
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

    /// Whether the `Err` read sent its dependency nothing — a refusal unsent
    /// passed on, or a request never built — no answer of the dependency: one
    /// forgives no failure a nested call owes its attempt.
    pub(crate) const fn unsent(self) -> bool {
        matches!(self.class, Some(Class::Unsent)) || self.unbuilt()
    }

    /// Whether the `Err` read is a request never built, the call's own to
    /// mend: a failure to the middleware, whose own request came built.
    pub(crate) const fn unbuilt(self) -> bool {
        matches!(self.class, Some(Class::Unbuilt))
    }

    /// Whether a fallback whose `fallback_if` is left out answers in place of
    /// the `Err` read: any but its dependency's own answer and a request
    /// never built.
    pub(crate) const fn falls_back(self) -> bool {
        !(matches!(self.class, Some(Class::Answer)) || self.unbuilt())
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
        // Sent nothing, whatever its error says above it: read before any status.
        if (Reading { class, asked }).unsent() {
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
    // An I/O error is read as a header refused or an error of reqwest's crates it
    // holds, as a reader over a body's stream makes of one; any other it holds stays
    // hidden, as core's chain readers find it.
    let read = held_by_io(link).unwrap_or(link);
    if header_refused(read) {
        return UNBUILT;
    }
    #[cfg(feature = "reqwest")]
    if let Some(stepped) = step_reqwest(read) {
        return stepped;
    }
    if let Some(beneath) = beneath_a_boundary(link) {
        return (None, None, beneath);
    }
    (None, None, link.source())
}

/// A link's class, its wait, and the link beneath it.
type Step<'e> = (
    Option<Class>,
    Option<Duration>,
    Option<&'e (dyn Error + 'static)>,
);

/// What a link saying its request was never built steps to: read before any
/// status, nothing beneath it.
const UNBUILT: Step<'static> = (Some(Class::Unbuilt), None, None);

/// [`step`] over an error of reqwest's crates, read as `nest-rs-reqwest` reads
/// its own request: never built, or its status, the wait it kept and the one
/// link beneath. `None` for any other link.
#[cfg(feature = "reqwest")]
fn step_reqwest<'e>(link: &'e (dyn Error + 'static)) -> Option<Step<'e>> {
    use nest_rs_reqwest::__private::{OwnRequest, own_request};

    Some(match own_request(link)? {
        OwnRequest::Unbuilt => UNBUILT,
        OwnRequest::Failed {
            status,
            retry_after,
            beneath,
        } => (
            status.map(|status| of_status(status.as_u16())),
            retry_after,
            beneath,
        ),
    })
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

    /// `http`'s refusal of a header value, as the app's own conversion makes it.
    fn header_value() -> http::header::InvalidHeaderValue {
        http::HeaderValue::from_str("a\nb").expect_err("a header value http refuses")
    }

    /// A header `http` refused is a request never built whoever converted it:
    /// the error itself, a source, a name, an `http::Error`, behind a pointer
    /// or an anyhow error, inside I/O errors, whatever status the error says
    /// above it. Any other refusal of `http`'s says no class.
    #[test]
    fn a_header_http_refused_is_read_unbuilt_whoever_converted_it() {
        let unbuilt = Some(Class::Unbuilt);
        let reading = read(&holding(header_value()), None);
        assert_eq!(
            reading,
            Reading {
                class: unbuilt,
                asked: None,
            }
        );
        assert!(!reading.fails() && reading.unsent() && !reading.falls_back());
        assert_eq!(
            read(&header_value(), None).class,
            unbuilt,
            "the error itself"
        );
        let name = http::HeaderName::from_bytes(b"x tenant").expect_err("no header name");
        assert_eq!(read(&holding(name), None).class, unbuilt, "a name");
        let whole = http::Error::from(header_value());
        assert_eq!(
            read(&holding(whole), None).class,
            unbuilt,
            "http's own error"
        );
        let shared = Pointing(Arc::new(header_value()));
        assert_eq!(read(&shared, None).class, unbuilt, "behind a pointer");
        let wrapped = Wrapping(anyhow::Error::new(header_value()));
        assert_eq!(read(&wrapped, None).class, unbuilt, "in an anyhow error");
        let streamed = holding(std::io::Error::other(std::io::Error::other(header_value())));
        assert_eq!(read(&streamed, None).class, unbuilt, "inside I/O errors");
        for said in [400, 502] {
            assert_eq!(
                read(&holding(header_value()), Some(problem(said))).class,
                unbuilt,
                "{said} said above it"
            );
        }
        let method = http::Method::from_bytes(b"A B").expect_err("no method");
        assert_eq!(
            read(&holding(http::Error::from(method)), None),
            Reading::default()
        );
    }

    /// The client the tests' requests are built with: one, its TLS set up once.
    #[cfg(feature = "reqwest")]
    static CLIENT: std::sync::LazyLock<reqwest::Client> =
        std::sync::LazyLock::new(reqwest::Client::new);

    /// reqwest's error for a request it refused a header of, a value a client's
    /// input made.
    #[cfg(feature = "reqwest")]
    fn refused_by_reqwest() -> reqwest::Error {
        CLIENT
            .get("https://upstream.example/")
            .header("x-tenant", "a\nb")
            .build()
            .expect_err("a header value reqwest refuses")
    }

    /// A request reqwest refused a header of was never built: read so bare, in
    /// a `ReqwestError`, beneath reqwest-middleware's error and held by an
    /// error of the app's own, whatever status that error says above it. It
    /// fails nothing, forgives nothing owed, and no fallback left unfiltered
    /// answers in its place.
    #[cfg(feature = "reqwest")]
    #[test]
    fn a_request_reqwest_refused_a_header_of_is_read_unbuilt() {
        use nest_rs_reqwest::ReqwestError;

        let unbuilt = Some(Class::Unbuilt);
        let reading = read(&refused_by_reqwest(), None);
        assert_eq!(
            reading,
            Reading {
                class: unbuilt,
                asked: None,
            },
            "bare"
        );
        assert!(!reading.fails() && reading.unsent() && !reading.falls_back());
        assert_eq!(read(&holding(refused_by_reqwest()), None).class, unbuilt);
        let kept = ReqwestError::from(refused_by_reqwest());
        assert!(kept.is_unbuilt());
        assert_eq!(read(&kept, None).class, unbuilt, "a ReqwestError");
        let sent = reqwest_middleware::Error::Reqwest(refused_by_reqwest());
        assert_eq!(
            read(&sent, None).class,
            unbuilt,
            "in reqwest-middleware's error"
        );
        let kept = ReqwestError::from(reqwest_middleware::Error::Reqwest(refused_by_reqwest()));
        assert_eq!(
            read(&kept, None).class,
            unbuilt,
            "a ReqwestError made of one"
        );
        for said in [400, 502] {
            assert_eq!(
                read(&holding(refused_by_reqwest()), Some(problem(said))).class,
                unbuilt,
                "{said} said above it"
            );
        }
        let other = ReqwestError::from(reqwest_middleware::Error::middleware(mute()));
        assert!(
            !other.is_unbuilt() && read(&other, None).class.is_none(),
            "a middleware's own failure"
        );
    }

    /// The failures of a client's middlewares holding a request never built: a
    /// token fetch whose header reqwest refused, one the middleware refused
    /// itself, and one beneath an anyhow context.
    #[cfg(feature = "reqwest")]
    fn middlewares_failures_unbuilt() -> [reqwest_middleware::Error; 3] {
        [
            reqwest_middleware::Error::middleware(refused_by_reqwest()),
            reqwest_middleware::Error::middleware(holding(header_value())),
            reqwest_middleware::Error::Middleware(
                anyhow::Error::new(header_value()).context("fetching the token"),
            ),
        ]
    }

    /// In a failure of the client's middlewares a refused header is a request
    /// never built too, whoever converted it, bare as in a `ReqwestError` made
    /// of it.
    #[cfg(feature = "reqwest")]
    #[test]
    fn a_header_refused_in_a_middlewares_own_failure_is_read_unbuilt() {
        use nest_rs_reqwest::ReqwestError;

        let unbuilt = Some(Class::Unbuilt);
        for bare in middlewares_failures_unbuilt() {
            assert_eq!(read(&bare, None).class, unbuilt);
            assert_eq!(read(&ReqwestError::from(bare), None).class, unbuilt);
        }
    }

    /// A URL reqwest refuses says no class, a failure: reqwest raises it as a
    /// builder error, as it raises a redirect it will not follow once the
    /// request was sent, so neither tells a request never built.
    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn a_url_reqwest_refused_says_no_class() {
        let refused = CLIENT
            .get("ftp://files.example/x")
            .send()
            .await
            .expect_err("no HTTP scheme");
        assert!(refused.is_builder());
        assert_eq!(read(&refused, None), Reading::default(), "bare");
        let kept = nest_rs_reqwest::ReqwestError::from(refused);
        assert!(!kept.is_unbuilt());
        assert_eq!(read(&kept, None), Reading::default(), "a ReqwestError");
        let unparsed = CLIENT
            .get("upstream.example")
            .build()
            .expect_err("no scheme");
        assert!(unparsed.is_builder());
        let sent = reqwest_middleware::Error::Reqwest(unparsed);
        assert_eq!(read(&sent, None), Reading::default());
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
    struct CutBody<E>(Option<E>);

    #[cfg(feature = "reqwest")]
    impl<E: Unpin> http_body::Body for CutBody<E> {
        type Data = &'static [u8];
        type Error = E;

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

    /// A reqwest error is read at its own link alone, as a `ReqwestError` is
    /// built off it: one reqwest's own holds — here a body failing with the
    /// error of another request, a header of which reqwest refused — says
    /// nothing of the request that was sent.
    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn a_reqwest_error_reqwests_own_holds_says_nothing() {
        let answer: reqwest::Response =
            http::Response::new(reqwest::Body::wrap(CutBody(Some(refused_by_reqwest())))).into();
        let failed = answer.text().await.expect_err("its body failed");
        assert_eq!(read(&failed, None), Reading::default(), "bare");
        let kept = nest_rs_reqwest::ReqwestError::from(failed);
        assert!(!kept.is_unbuilt());
        assert_eq!(read(&kept, None), Reading::default(), "a ReqwestError");
    }

    /// What a body's stream fails with: an error of the app's own holding the
    /// error of another request, a part's fetch.
    #[cfg(feature = "reqwest")]
    #[derive(Debug, thiserror::Error)]
    #[error("the part failed")]
    struct PartFailed(#[source] reqwest::Error);

    /// A reqwest error says its own request alone, bare as in the
    /// `ReqwestError` built off it: what a body's stream failed with beneath
    /// it — another request's `404`, or its refused header, held by an error
    /// of the app's — says nothing of the request that was sent.
    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn a_reqwest_error_says_its_own_request_alone_bare_as_kept() {
        use nest_rs_reqwest::ReqwestError;

        async fn cut_by(part: reqwest::Error) -> reqwest::Error {
            let body = reqwest::Body::wrap(CutBody(Some(PartFailed(part))));
            let answer: reqwest::Response = http::Response::new(body).into();
            answer.text().await.expect_err("its body failed")
        }
        fn missing() -> reqwest::Error {
            let answer = http::Response::builder().status(404).body("");
            reqwest::Response::from(answer.expect("an answer"))
                .error_for_status()
                .expect_err("a 404")
        }

        let parts: [fn() -> reqwest::Error; 2] = [missing, refused_by_reqwest];
        for part in parts {
            let bare = cut_by(part()).await;
            assert_eq!(read(&bare, None), Reading::default(), "bare");
            let kept = ReqwestError::from(cut_by(part()).await);
            assert!(!kept.is_unbuilt());
            assert_eq!(read(&kept, None), Reading::default(), "a ReqwestError");
        }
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
