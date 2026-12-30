//! [`ReqwestError`] — a request made with reqwest that failed, as an app's
//! call to another service answers it: the status its dependency answered and
//! the wait it asked, never the URL it was sent to nor a word that dependency
//! wrote but what a middleware's own sentence quotes, its URLs and status
//! phrases cut.

use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::__private::{
    KeptCause, MarkedProblem, header_refused, held_by_io, link_as, told,
};
use nest_rs_core::{Problem, ToProblem};
use reqwest::{Response, StatusCode};

/// A request made with reqwest that failed: the status its dependency
/// answered, or the failure that left it with none — a transport's, a body's
/// that did not decode, a middleware's, or a header refused, the request then
/// never built ([`is_unbuilt`](Self::is_unbuilt)).
///
/// Built by `?` from `reqwest::Error` and, under the `middleware` feature,
/// `reqwest_middleware::Error`, and from an answer whose status is `400` or
/// above by [`for_status`](Self::for_status), which keeps the
/// `Retry-After` a `429` or a `503` asks, where reqwest's own
/// `error_for_status` drops every header. The status is read off the answer
/// alone: one built from reqwest-middleware's error holds the failure of the
/// client's middlewares and says none, since a status there may be another
/// request's — a token fetch's a middleware sent with `?`.
///
/// It says no URL past its origin, no reason phrase and no text a dependency
/// wrote, in its `Display` as in its `Debug`, which prints the status's code
/// and the wait it read off the answer; the failure of a middleware it keeps is
/// told at every read. A status is said by its code, and a failure as a
/// resilience policy's lines tell one — by what `nest-rs-reqwest` reads of
/// reqwest's errors, a middleware's own sentence with each URL in it cut to its
/// origin and each status reqwest says, in its sentence or its `Debug`, without
/// its phrase — so every reader of its chain, a line, a `{:?}`, a report, says
/// the same. A value another middleware's sentence quotes that is no URL and no
/// status's phrase is said as it reads — a URL written in parts, as a request's
/// `{:?}` prints one, among them, and what follows a whitespace, a control
/// character, a double quote or an angle bracket a URL's path, query or
/// fragment holds unencoded, or its userinfo beside a `/`, `?`, `#` or `\`,
/// where that URL is read as ending — but after a status reqwest's sentence says
/// with its phrase, where nothing more is said.
///
/// It answers every edge opaquely through [`ToProblem`], the server's own
/// failure, but for a resilience policy's refusal its request met — its
/// client's own policy's, or one a middleware's own request met — whose `503`
/// and `Retry-After` it hands on, there and to every reader of its chain; and
/// it is `Clone`, its cause shared between the clones. A method calling
/// another service answers it as its error,
/// `Result<String, ResilienceError<ReqwestError>>`; an error of the app's own
/// holds it as its `#[source]` (`#[from]`), never behind
/// `#[error(transparent)]`, whose `source()` skips it, where no policy reads
/// its status.
///
/// ```
/// use nest_rs_reqwest::ReqwestError;
///
/// async fn page(url: &str) -> Result<String, ReqwestError> {
///     let answered = ReqwestError::for_status(reqwest::get(url).await?)?;
///     Ok(answered.text().await?)
/// }
///
/// let answer = http::Response::builder()
///     .status(503)
///     .header("retry-after", "7")
///     .body("down for maintenance")
///     .expect("an answer");
/// let failed = ReqwestError::for_status(answer.into()).expect_err("a 503");
/// assert_eq!(failed.status(), Some(reqwest::StatusCode::SERVICE_UNAVAILABLE));
/// assert_eq!(failed.retry_after(), Some(std::time::Duration::from_secs(7)));
/// assert_eq!(failed.to_string(), "the dependency answered 503");
/// ```
#[derive(Clone)]
pub struct ReqwestError {
    status: Option<StatusCode>,
    retry_after: Option<Duration>,
    unbuilt: bool,
    cause: Option<Arc<Cause>>,
}

/// What a `ReqwestError` keeps of the failure that left it with no status, as
/// every reader of its chain reads it: told as a resilience policy's lines tell
/// a failure — a middleware's own sentence may quote a URL or reqwest's
/// sentence for a status — and, beneath it, the refusal of a resilience policy
/// on the client alone.
struct Cause(Box<dyn Error + Send + Sync>);

impl Cause {
    /// The refusal's problem it hands out, where the failure holds one beneath
    /// a sentence of its own.
    fn handed_out(&self) -> Option<&(dyn Error + 'static)> {
        refusal(&*self.0)
    }

    /// What it says of the failure: its chain as a line tells it, but for the
    /// problem it hands out, which that link says, so a reader joining every
    /// link's sentence — anyhow's `{:#}` — says it once.
    fn said(&self) -> String {
        let chain = told(&*self.0);
        let Some(refused) = self.handed_out() else {
            return chain;
        };
        let problem = nest_rs_core::error_message(refused);
        match chain
            .strip_suffix(problem.as_str())
            .and_then(|above| above.strip_suffix(": "))
        {
            Some(above) => above.to_owned(),
            None => chain,
        }
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said())
    }
}

impl fmt::Debug for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A `{:?}` reads no link: the problem `said` leaves to the one handing it out
        // is said here.
        fmt::Debug::fmt(&told(&*self.0), f)
    }
}

// The refusal's problem is the one link handed out as it is, for an edge and a job
// to read its `503` and its wait: a problem the framework marked, holding no value.
// Every link above it, a middleware's own sentence among them, is told in this one's.
impl Error for Cause {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.handed_out()
    }
}

nest_rs_core::inventory::submit! { KeptCause::new(failure_kept) }

/// The whole of the failure `link` tells, for who answers nobody: what the cause
/// of a [`ReqwestError`] keeps, or reqwest-middleware's error.
fn failure_kept<'e>(link: &'e (dyn Error + 'static)) -> Option<&'e (dyn Error + 'static)> {
    if let Some(cause) = link.downcast_ref::<Cause>() {
        return Some(&*cause.0);
    }
    #[cfg(feature = "middleware")]
    if let Some(sent) = link_as::<reqwest_middleware::Error>(link) {
        return Some(held(sent));
    }
    None
}

// Beneath reqwest-middleware's error, which holds a middleware's own failure, every
// search for what to answer reads a policy's refusal alone: a status or a problem
// there may be another request's, a token fetch's `401`.
#[cfg(feature = "middleware")]
nest_rs_core::inventory::submit! { nest_rs_core::__private::AnswerBoundary::new(refused_beneath) }

/// Where `link` is reqwest-middleware's error, or an I/O error holding it at
/// any depth, the refusal of a resilience policy in the failure it holds, the
/// one link read beneath it, if any; `None` for any other link.
#[cfg(feature = "middleware")]
fn refused_beneath<'e>(
    link: &'e (dyn Error + 'static),
) -> Option<Option<&'e (dyn Error + 'static)>> {
    let sent = link_as::<reqwest_middleware::Error>(link)
        .or_else(|| held_by_io(link).and_then(link_as::<reqwest_middleware::Error>))?;
    Some(refusal(held(sent)))
}

/// The failure reqwest-middleware's `error` holds, the link it is read as:
/// its `source()` is that failure's own.
#[cfg(feature = "middleware")]
fn held(error: &reqwest_middleware::Error) -> &(dyn Error + 'static) {
    match error {
        reqwest_middleware::Error::Reqwest(failed) => failed,
        reqwest_middleware::Error::Middleware(failed) => &**failed,
    }
}

/// The problem of a resilience policy's refusal beneath `failure` — the
/// client's own policy's, or one a middleware's own request met: a link of its
/// chain, never `failure` itself, which says a sentence of its own. The one
/// link the cause of a [`ReqwestError`] hands out.
fn refusal<'e>(failure: &'e (dyn Error + 'static)) -> Option<&'e (dyn Error + 'static)> {
    // By position: a newtype holding the problem shares its address.
    links(failure).skip(1).find(|&link| is_refusal(link))
}

/// `failure`'s chain, `failure` first, an I/O error read as the error it holds.
fn links<'e>(
    failure: &'e (dyn Error + 'static),
) -> impl Iterator<Item = &'e (dyn Error + 'static)> {
    std::iter::successors(Some(failure), |&link| {
        held_by_io(link).or_else(|| link.source())
    })
}

/// Whether `link` is a refusal's problem: marked by the framework, and only of
/// the shape every refusal answers.
fn is_refusal(link: &(dyn Error + 'static)) -> bool {
    link_as::<MarkedProblem>(link).is_some_and(|marked| refused(marked.problem()))
}

/// Whether `problem` has the one shape a refusal answers: a `503`
/// `UNAVAILABLE`, at most its `Retry-After`. The mark is tier 2, so a problem
/// forged under it over anything else — another status, a detail or errors a
/// dependency wrote — stays the failure's own, answered opaquely.
fn refused(problem: &Problem) -> bool {
    // Whole, never field by field: a server error's `detail()` and `errors()` read `None`.
    let shape = Problem::new(
        StatusCode::SERVICE_UNAVAILABLE.as_u16(),
        nest_rs_core::code::UNAVAILABLE,
    );
    let shape = match problem.retry_after() {
        Some(seconds) => shape.with_retry_after(seconds),
        None => shape,
    };
    *problem == shape
}

/// Whether `error` is reqwest refusing a header of a request it was building —
/// a name or a value it does not take — which sent nothing. Read off its kind
/// and its cause together, `http`'s refusal of one as every reader of a chain
/// tells it: the kind alone says less, reqwest raising a URL it refuses, a
/// body it cannot serialize, and a redirect it will not follow once the
/// request was sent, as builder errors too (`.claude/upstream/reqwest.md`).
/// Read at this error alone: what it holds beneath is another request's.
fn unbuilt(error: &reqwest::Error) -> bool {
    error.is_builder() && error.source().is_some_and(header_refused)
}

/// Whether the failure of a client's middlewares `error` holds a request never
/// built: reqwest's refusal of a header of the client's own, or a header
/// refused in a middleware's own failure — a token fetch's — whoever converted
/// it.
#[cfg(feature = "middleware")]
fn unbuilt_beneath(error: &reqwest_middleware::Error) -> bool {
    never_built(held(error))
}

/// Whether a link of `failure`'s chain, `failure` first, says a request was
/// never built: `http`'s refusal of a header, or the first error of reqwest's
/// crates the chain holds, which says it of its own request and ends the
/// reading — what a request that was sent holds beneath is another's.
#[cfg(feature = "middleware")]
fn never_built(failure: &(dyn Error + 'static)) -> bool {
    for link in links(failure) {
        if header_refused(link) {
            return true;
        }
        if let Some(own) = own_request(link) {
            return matches!(own, OwnRequest::Unbuilt);
        }
    }
    false
}

/// What an error of reqwest's crates says of its own request.
#[derive(Clone, Copy, Debug)]
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2: a resilience policy matches it, and a new member must reach its class"
)]
pub enum OwnRequest<'e> {
    /// A header of it was refused, so it was never built.
    Unbuilt,
    /// It failed otherwise.
    Failed {
        /// The status it was answered, where that status is its own.
        status: Option<StatusCode>,
        /// The wait the answer asked.
        retry_after: Option<Duration>,
        /// The one link read beneath: a resilience policy's refusal.
        beneath: Option<&'e (dyn Error + 'static)>,
    },
}

/// What `link` says of its own request where it is an error of reqwest's
/// crates — a [`ReqwestError`], reqwest's own, reqwest-middleware's — read as
/// a `ReqwestError` built off it reads, and `None` for any other link: the one
/// reading of those errors a resilience policy meeting one in a chain makes.
pub fn own_request<'e>(link: &'e (dyn Error + 'static)) -> Option<OwnRequest<'e>> {
    if let Some(kept) = link_as::<ReqwestError>(link) {
        return Some(if kept.is_unbuilt() {
            OwnRequest::Unbuilt
        } else {
            OwnRequest::Failed {
                status: kept.status(),
                retry_after: kept.retry_after(),
                beneath: kept.cause.as_deref().and_then(Cause::handed_out),
            }
        });
    }
    if let Some(failed) = link_as::<reqwest::Error>(link) {
        return Some(if unbuilt(failed) {
            OwnRequest::Unbuilt
        } else {
            OwnRequest::Failed {
                status: failed.status(),
                retry_after: None,
                beneath: refusal(failed),
            }
        });
    }
    #[cfg(feature = "middleware")]
    if let Some(sent) = link_as::<reqwest_middleware::Error>(link) {
        // No status: one there may be another request's, a token fetch's.
        return Some(if unbuilt_beneath(sent) {
            OwnRequest::Unbuilt
        } else {
            OwnRequest::Failed {
                status: None,
                retry_after: None,
                beneath: refusal(held(sent)),
            }
        });
    }
    None
}

impl ReqwestError {
    /// `response` as it came when its status is under `400`, else the error
    /// that status is — a client's, a server's, or one past `599` — with the
    /// wait a `429`'s or a `503`'s `Retry-After` asks, in seconds or as an
    /// HTTP-date counted from the answer's own `Date`.
    ///
    /// # Errors
    ///
    /// The error the answer's status is, from `400` up.
    pub fn for_status(response: Response) -> Result<Response, Self> {
        let status = response.status();
        // From `400` up: a status past `599`, which `http` takes, answers no success.
        if status.as_u16() < 400 {
            return Ok(response);
        }
        Err(Self {
            status: Some(status),
            retry_after: crate::retry_after::asked(&response),
            unbuilt: false,
            cause: None,
        })
    }

    /// The status the dependency answered, or `None` for a request it answered
    /// none to — and for an error built from reqwest-middleware's, whatever it
    /// answered, a status there being maybe another request's.
    #[must_use]
    pub const fn status(&self) -> Option<StatusCode> {
        self.status
    }

    /// The wait the dependency asked before the request is sent again: what
    /// [`for_status`](Self::for_status) read off a `429` or a `503`, and `None`
    /// for an error built from reqwest's, which keeps no header. A resilience
    /// policy reads it; no `Problem` holds it, since every edge would answer
    /// one, so a queue job failing with the error waits its own backoff.
    #[must_use]
    pub const fn retry_after(&self) -> Option<Duration> {
        self.retry_after
    }

    /// Whether the request was never built, so nothing was sent: reqwest
    /// refused a header of it — a name or a value it does not take, as a
    /// client's input makes — or, built from reqwest-middleware's error, a
    /// middleware of the client refused one, of the client's request or of one
    /// it made of its own. A resilience policy reads it [as the call's own to
    /// mend][resilience#what-counts-as-a-failure].
    /// A URL reqwest refuses, and a body it cannot serialize, say `false`:
    /// reqwest raises each as it raises a redirect it will not follow, once the
    /// request was sent.
    ///
    #[doc = concat!("[resilience#what-counts-as-a-failure]: https://nestrs.dev/", env!("CARGO_PKG_VERSION_MAJOR"), ".x/resilience/#what-counts-as-a-failure")]
    #[must_use]
    pub const fn is_unbuilt(&self) -> bool {
        self.unbuilt
    }
}

impl From<reqwest::Error> for ReqwestError {
    fn from(error: reqwest::Error) -> Self {
        match error.status() {
            // Its URL and the phrase the peer wrote are all it holds beside.
            Some(status) => Self {
                status: Some(status),
                retry_after: None,
                unbuilt: false,
                cause: None,
            },
            None => Self {
                status: None,
                retry_after: None,
                unbuilt: unbuilt(&error),
                cause: Some(Arc::new(Cause(Box::new(error.without_url())))),
            },
        }
    }
}

// The failure of the client's middlewares says no status: one there may be another
// request's, a token fetch's a middleware sent with `?`.
#[cfg(feature = "middleware")]
impl From<reqwest_middleware::Error> for ReqwestError {
    fn from(error: reqwest_middleware::Error) -> Self {
        let unbuilt = unbuilt_beneath(&error);
        let failure: Box<dyn Error + Send + Sync> = match error {
            reqwest_middleware::Error::Reqwest(error) => Box::new(error.without_url()),
            reqwest_middleware::Error::Middleware(error) => nest_rs_core::boxed_error(error),
        };
        Self {
            status: None,
            retry_after: None,
            unbuilt,
            cause: Some(Arc::new(Cause(failure))),
        }
    }
}

impl fmt::Display for ReqwestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "the dependency answered {}", status.as_str()),
            None => f.write_str("the request failed"),
        }
    }
}

impl fmt::Debug for ReqwestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReqwestError")
            .field("status", &self.status.map(|status| status.as_u16()))
            .field("retry_after", &self.retry_after)
            .field("unbuilt", &self.unbuilt)
            .field("cause", &self.cause.as_deref())
            .finish()
    }
}

// The cause is handed out told: reqwest's own `Display` and `Debug`, which a report
// and a `{:?}` print, quote what its peer wrote.
impl Error for ReqwestError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

/// Opaque, the server's own failure, but for a refusal of a resilience policy
/// the request met on its client, whose problem it answers: a problem any
/// other middleware answered with is the server's outbound failure, never the
/// client's.
impl ToProblem for ReqwestError {
    fn to_problem(&self) -> Option<Problem> {
        let refused = self.cause.as_deref()?.handed_out()?;
        link_as::<Problem>(refused).cloned()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[cfg(feature = "middleware")]
    use nest_rs_core::__private::find_in_chain;
    use reqwest::ResponseBuilderExt;

    use super::*;

    /// Where the tests' answers come from: a URL whose path holds a token, as
    /// a webhook's does.
    const SENT_TO: &str = "https://upstream.example/previews/secret-token";

    /// An answer of `status` to a request sent to [`SENT_TO`], asking
    /// `retry_after` when given one, its body `body`.
    fn answered(status: u16, retry_after: Option<&str>, body: &'static str) -> Response {
        let mut answer = http::Response::builder()
            .status(status)
            .url(SENT_TO.parse().expect("a URL"));
        if let Some(asked) = retry_after {
            answer = answer.header(reqwest::header::RETRY_AFTER, asked);
        }
        answer.body(body).expect("an answer").into()
    }

    /// A `503` asking its wait as an HTTP-date thirty seconds past its own
    /// `Date`, both in 1994: a wait read off the local clock would be none.
    fn answered_by_date() -> Response {
        http::Response::builder()
            .status(503)
            .header(reqwest::header::DATE, "Sun, 06 Nov 1994 08:49:37 GMT")
            .header(
                reqwest::header::RETRY_AFTER,
                "Sun, 06 Nov 1994 08:50:07 GMT",
            )
            .body("")
            .expect("an answer")
            .into()
    }

    /// `for_status` reads a `Retry-After` HTTP-date against the answer's own
    /// `Date`, never the local clock.
    #[test]
    fn an_http_date_is_counted_from_the_answers_own_date() {
        let failed = ReqwestError::for_status(answered_by_date()).expect_err("a 503");
        assert_eq!(failed.retry_after(), Some(Duration::from_secs(30)));
    }

    /// An answer of `status`, asking `retry_after` when given one.
    fn answer(status: u16, retry_after: Option<&str>) -> Response {
        answered(status, retry_after, "")
    }

    /// Whether `printed` says nothing of where the request was sent.
    fn holds_no_url(printed: &str) -> bool {
        !printed.contains("secret-token") && !printed.contains("upstream.example")
    }

    /// The URL of the reqwest error `failed` keeps as its cause, which no
    /// reader of its chain reaches.
    fn kept_url(failed: &ReqwestError) -> Option<&reqwest::Url> {
        let cause = failed.cause.as_deref().expect("a cause");
        let kept = cause
            .0
            .downcast_ref::<reqwest::Error>()
            .expect("reqwest's error");
        kept.url()
    }

    /// A status from `400` up, one past `599` included, is the error, its wait
    /// read off a `429` or a `503` alone; any other answer is handed back as it
    /// came.
    #[test]
    fn an_answer_failing_by_its_status_is_the_error_and_a_429_or_a_503_keeps_its_wait() {
        for (status, waits) in [
            (400, false),
            (404, false),
            (408, false),
            (429, true),
            (500, false),
            (502, false),
            (503, true),
            (504, false),
            (600, false),
            (999, false),
        ] {
            let failed = ReqwestError::for_status(answer(status, Some("7"))).expect_err("an error");
            assert_eq!(failed.status().map(|status| status.as_u16()), Some(status));
            assert_eq!(
                failed.retry_after(),
                waits.then_some(Duration::from_secs(7)),
                "{status}"
            );
            assert_eq!(
                failed.to_string(),
                format!("the dependency answered {status}")
            );
        }
        for status in [200, 204, 301, 304] {
            let answered = ReqwestError::for_status(answer(status, Some("7"))).expect("no error");
            assert_eq!(answered.status().as_u16(), status);
        }
    }

    /// reqwest's status error keeps its status, and nothing of the URL it was
    /// sent to, by any reader.
    #[test]
    fn a_status_error_of_reqwests_keeps_its_status_alone() {
        let refused = answer(404, None).error_for_status().expect_err("a 404");
        assert!(
            refused.to_string().contains("secret-token"),
            "reqwest's own says it"
        );
        let failed = ReqwestError::from(refused);
        assert_eq!(failed.status(), Some(StatusCode::NOT_FOUND));
        assert_eq!(failed.retry_after(), None);
        let printed = nest_rs_testing::printed(&failed);
        assert!(holds_no_url(&printed), "{printed}");
        assert_eq!(
            nest_rs_core::error_message(&failed),
            "the dependency answered 404"
        );
    }

    /// A body failing at its first read with the error it holds.
    struct Failing<E>(Option<E>);

    impl<E: Unpin> http_body::Body for Failing<E> {
        type Data = &'static [u8];
        type Error = E;

        fn poll_frame(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
            std::task::Poll::Ready(self.0.take().map(Err))
        }
    }

    /// A header reqwest refuses — a name or a value it does not take — is the
    /// request never built its error tells apart, its URL taken out or not. A
    /// URL it refuses is not, raised as a redirect it will not follow is; nor
    /// is an answer's status, nor a body failing with `http`'s own error.
    #[tokio::test]
    async fn a_header_reqwest_refused_is_unbuilt_and_no_other_failure_is() {
        let client = reqwest::Client::new();
        let refused = |name: &str, value: &str| {
            client
                .get(SENT_TO)
                .header(name, value)
                .build()
                .expect_err("a header reqwest refuses")
        };
        for (name, value) in [("x-tenant", "a\nb"), ("x tenant", "a")] {
            assert!(unbuilt(&refused(name, value)), "{name}: {value:?}");
            assert!(
                unbuilt(&refused(name, value).without_url()),
                "{name}: {value:?}"
            );
            assert!(
                ReqwestError::from(refused(name, value)).is_unbuilt(),
                "{name}: {value:?}"
            );
        }
        #[cfg(feature = "middleware")]
        {
            let sent = reqwest_middleware::Error::Reqwest(refused("x-tenant", "a\nb"));
            assert!(ReqwestError::from(sent).is_unbuilt());
            let own = reqwest_middleware::Error::middleware(std::io::Error::other("no route"));
            assert!(!ReqwestError::from(own).is_unbuilt());
            let fetched = reqwest_middleware::Error::middleware(refused("authorization", "a\nb"));
            assert!(unbuilt_beneath(&fetched) && ReqwestError::from(fetched).is_unbuilt());
            let converted = reqwest::header::HeaderValue::from_str("a\nb").expect_err("no value");
            let converted = reqwest_middleware::Error::middleware(std::io::Error::other(converted));
            assert!(unbuilt_beneath(&converted) && ReqwestError::from(converted).is_unbuilt());
        }

        let no_scheme = client
            .get("upstream.example/previews")
            .build()
            .expect_err("no scheme");
        assert!(
            no_scheme.is_builder() && !unbuilt(&no_scheme),
            "{no_scheme:?}"
        );
        let not_http = client
            .get("ftp://files.example/x")
            .send()
            .await
            .expect_err("no HTTP scheme");
        assert!(not_http.is_builder() && !unbuilt(&not_http), "{not_http:?}");
        assert!(!ReqwestError::from(not_http).is_unbuilt());
        let status = answer(404, None).error_for_status().expect_err("a 404");
        assert!(!ReqwestError::from(status).is_unbuilt());
        let answered = ReqwestError::for_status(answer(503, None)).expect_err("a 503");
        assert!(!answered.is_unbuilt());

        let header = reqwest::header::HeaderValue::from_str("a\nb").expect_err("no value");
        let cut: Response = http::Response::new(reqwest::Body::wrap(Failing(Some(
            http::Error::from(header),
        ))))
        .into();
        let unread = cut.text().await.expect_err("its body failed");
        let body = std::iter::successors(unread.source(), |&link| link.source())
            .filter_map(|link| link.downcast_ref::<reqwest::Error>())
            .find(|held| held.source().is_some_and(|cause| cause.is::<http::Error>()))
            .expect("the reqwest error holding http's");
        assert!(!body.is_builder() && !unbuilt(body), "{body:?}");
        #[cfg(feature = "middleware")]
        {
            let sent = reqwest_middleware::Error::middleware(unread);
            assert!(
                !ReqwestError::from(sent).is_unbuilt(),
                "a request that was sent says nothing of a header beneath it"
            );
        }
    }

    /// A header reqwest refused is told as one — its cause by `http`'s constant
    /// sentence, the request `unbuilt` in its `Debug` — and never by its name
    /// or its value; a URL reqwest refuses prints as the builder error it is.
    #[test]
    fn a_refused_header_is_told_without_its_name_or_its_value() {
        let client = reqwest::Client::new();
        let value = client
            .get(SENT_TO)
            .bearer_auth("sk_live_51\n")
            .build()
            .expect_err("no header value");
        let name = client
            .get(SENT_TO)
            .header("x sk_live_51", "a")
            .build()
            .expect_err("no header name");
        for (refused, cause) in [
            (value, "failed to parse header value"),
            (name, "invalid HTTP header name"),
        ] {
            let failed = ReqwestError::from(refused);
            assert_eq!(
                nest_rs_core::error_message(&failed),
                format!("the request failed: builder error: {cause}")
            );
            assert_eq!(
                format!("{failed:?}"),
                format!(
                    "ReqwestError {{ status: None, retry_after: None, unbuilt: true, cause: \
                     Some({:?}) }}",
                    format!("builder error: {cause}")
                )
            );
            let printed = nest_rs_testing::printed(&failed);
            assert!(
                !printed.contains("sk_live_51") && holds_no_url(&printed),
                "{printed}"
            );
        }
        let url = client
            .get("upstream.example/previews")
            .build()
            .expect_err("no scheme");
        let failed = ReqwestError::from(url);
        assert_eq!(
            nest_rs_core::error_message(&failed),
            "the request failed: builder error"
        );
        assert!(
            format!("{failed:?}").contains("unbuilt: false"),
            "{failed:?}"
        );
    }

    /// A failure with no status — here a body that did not decode — keeps its
    /// cause said as `nest-rs-reqwest` says it, and nothing of the URL, in its
    /// `Display`, its `Debug`, its chain and its clones.
    #[tokio::test]
    async fn a_failure_with_no_status_holds_no_url_by_any_reader() {
        let undecoded = answered(200, None, "{\"post\": \"sk_live_51\"")
            .json::<u32>()
            .await
            .expect_err("not a number");
        assert!(
            undecoded.to_string().contains("secret-token"),
            "reqwest's own says it"
        );
        let failed = ReqwestError::from(undecoded);
        assert_eq!(failed.status(), None);
        assert_eq!(
            kept_url(&failed),
            None,
            "kept without it, whatever reads it"
        );
        for printed in [
            nest_rs_testing::printed(&failed),
            nest_rs_testing::printed(&failed.clone()),
            format!("{failed:?}"),
        ] {
            assert!(holds_no_url(&printed), "{printed}");
            assert!(!printed.contains("sk_live_51"), "{printed}");
        }
        assert_eq!(
            nest_rs_core::error_message(&failed),
            "the request failed: error decoding response body: invalid type: a map, expected u32 \
             at line 1 column 0"
        );
    }

    /// A body whose decoder quotes the value it refused — a string where a
    /// number was expected — is said without it by every reader, reqwest's own
    /// `Debug` quoting it.
    #[tokio::test]
    async fn a_body_its_decoder_quotes_is_said_without_its_value_by_any_reader() {
        let undecoded = answered(200, None, "\"sk_live_51\"")
            .json::<u32>()
            .await
            .expect_err("not a number");
        assert!(
            format!("{undecoded:?}").contains("sk_live_51"),
            "serde_json's own error quotes it: {undecoded:?}"
        );
        let failed = ReqwestError::from(undecoded);
        for printed in [nest_rs_testing::printed(&failed), format!("{failed:?}")] {
            assert!(!printed.contains("sk_live_51"), "{printed}");
        }
    }

    /// A body whose read fails with an I/O error quoting what its peer sent,
    /// which reqwest's own `Debug` prints of its cause.
    struct Quoting;

    impl http_body::Body for Quoting {
        type Data = &'static [u8];
        type Error = std::io::Error;

        fn poll_frame(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
            std::task::Poll::Ready(Some(Err(std::io::Error::other("the peer sent sk_live_51"))))
        }
    }

    /// A failure's cause is said as this crate says reqwest's errors, by every
    /// reader, `Debug` included, never as it debugs itself.
    #[tokio::test]
    async fn a_failures_cause_is_said_by_what_this_crate_reads_never_as_it_debugs_itself() {
        let answered: Response = http::Response::builder()
            .body(reqwest::Body::wrap(Quoting))
            .expect("an answer")
            .into();
        let unread = answered.text().await.expect_err("the body failed");
        assert!(
            format!("{unread:?}").contains("sk_live_51"),
            "reqwest's own `Debug` quotes it: {unread:?}"
        );
        let failed = ReqwestError::from(unread);
        for printed in [nest_rs_testing::printed(&failed), format!("{failed:?}")] {
            assert!(!printed.contains("sk_live_51"), "{printed}");
        }
    }

    /// An error built from a status answers opaquely; it holds no problem.
    #[test]
    fn a_failed_request_answers_opaquely() {
        let failed = ReqwestError::for_status(answer(503, Some("7"))).expect_err("a 503");
        assert_eq!(failed.to_problem(), None);
    }

    /// A middleware's own failure is said as `error_message` says it, each URL
    /// its sentence quotes cut to its origin, by every reader: a token fetch
    /// failing quotes the address it was sent to, query and all.
    #[cfg(feature = "middleware")]
    #[test]
    fn a_middlewares_failure_quoting_a_url_is_said_with_it_cut_to_its_origin() {
        let quoted = std::io::Error::other(
            "token refresh against https://idp.example/token?client_secret=s3cr3t failed",
        );
        let failed = ReqwestError::from(reqwest_middleware::Error::middleware(quoted));
        for printed in [nest_rs_testing::printed(&failed), format!("{failed:?}")] {
            assert!(!printed.contains("s3cr3t"), "{printed}");
            assert!(!printed.contains("/token"), "{printed}");
        }
        assert_eq!(
            nest_rs_core::error_message(&failed),
            "the request failed: token refresh against https://idp.example failed"
        );
    }

    /// A refusal of a resilience policy on the client, as `nest-rs-resilience`
    /// makes one: a sentence of the framework's, its problem beneath it,
    /// marked.
    #[cfg(feature = "middleware")]
    #[derive(Debug)]
    struct Refused(nest_rs_core::__private::MarkedProblem);

    #[cfg(feature = "middleware")]
    impl fmt::Display for Refused {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("the circuit breaker is open")
        }
    }

    #[cfg(feature = "middleware")]
    impl Error for Refused {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    /// The `503` an open breaker answers, asking thirty seconds.
    #[cfg(feature = "middleware")]
    fn open() -> Problem {
        Problem::new(503, nest_rs_core::code::UNAVAILABLE).with_retry_after(30)
    }

    /// A request the client's own policy refused, as reqwest-middleware hands
    /// the refusal back.
    #[cfg(feature = "middleware")]
    fn refused_by_the_clients_policy() -> reqwest_middleware::Error {
        enum Unsent {}
        let marked = nest_rs_core::__private::MarkedProblem::new::<Unsent>(open());
        reqwest_middleware::Error::middleware(Refused(marked))
    }

    /// A refusal of the client's own policy is handed on to every reader of
    /// the chain — an edge's search for what to answer, a job's for the wait it
    /// asks, a report, a `{:?}`, which reads no link — as the refusal's sentence
    /// and its problem, and through `ToProblem` as the problem it answers.
    #[cfg(feature = "middleware")]
    #[test]
    fn a_refusal_of_the_clients_policy_is_handed_on_to_every_reader_of_the_chain() {
        let failed = ReqwestError::from(refused_by_the_clients_policy());
        assert_eq!(find_in_chain::<Problem>(&failed), Some(&open()));
        assert_eq!(failed.to_problem(), Some(open()));
        assert_eq!(
            nest_rs_core::error_message(&failed),
            format!(
                "the request failed: the circuit breaker is open: {}",
                open()
            )
        );
        assert_eq!(
            format!("{failed:?}"),
            format!(
                "ReqwestError {{ status: None, retry_after: None, unbuilt: false, cause: Some({:?}) }}",
                format!("the circuit breaker is open: {}", open())
            )
        );
        let shared = failed.clone();
        assert_eq!(find_in_chain::<Problem>(&shared), Some(&open()));
        let joined = std::iter::successors(Some(&failed as &(dyn Error + 'static)), |&link| {
            link.source()
        })
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ");
        assert_eq!(
            joined,
            format!(
                "the request failed: the circuit breaker is open: {}",
                open()
            ),
            "each link said once by a reader joining them, as anyhow's `{{:#}}` does"
        );
    }

    /// A marked problem of another shape than a refusal's — forged through
    /// the tier-2 mark over another status, or over a `503` carrying what a
    /// dependency wrote — is answered opaquely, and found by no reader.
    #[cfg(feature = "middleware")]
    #[test]
    fn a_marked_problem_of_another_shape_is_answered_opaquely() {
        enum Forged {}
        let unavailable = || Problem::new(503, nest_rs_core::code::UNAVAILABLE);
        for forged in [
            Problem::new(401, nest_rs_core::code::UNAUTHENTICATED),
            Problem::new(500, nest_rs_core::code::UNAVAILABLE),
            Problem::new(503, nest_rs_core::code::INTERNAL),
            unavailable().with_detail("the partner said: shard db-7 holds sk_live_51"),
            unavailable().with_errors(serde_json::json!({ "token": "sk_live_51" })),
        ] {
            let marked = nest_rs_core::__private::MarkedProblem::new::<Forged>(forged);
            let failed = ReqwestError::from(reqwest_middleware::Error::middleware(Refused(marked)));
            assert_eq!(failed.to_problem(), None);
            assert_eq!(find_in_chain::<Problem>(&failed), None);
        }
    }

    /// What a middleware failed on is no answer to a client, and all of it is read by
    /// who answers nobody: a commit in doubt beneath it is never sent again.
    #[cfg(feature = "middleware")]
    #[test]
    fn who_answers_nobody_reads_the_whole_of_a_middlewares_failure() {
        use nest_rs_core::__private::kept_links;

        let lost = || Fetching(open());
        let bare = || reqwest_middleware::Error::middleware(lost());
        let wrapped = || {
            let context = nest_rs_core::anyhow::Error::new(lost()).context("posting the audit");
            reqwest_middleware::Error::Middleware(context)
        };
        for (sent, told) in [
            (bare(), ReqwestError::from(bare())),
            (wrapped(), ReqwestError::from(wrapped())),
        ] {
            for failed in [&sent as &(dyn Error + 'static), &told] {
                assert!(find_in_chain::<Fetching>(failed).is_none(), "{failed:?}");
                let kept = kept_links(failed).any(|link| link_as::<Fetching>(link).is_some());
                assert!(kept, "{failed:?}");
            }
        }
    }

    /// A problem another middleware answers with is the server's own failure:
    /// answered opaquely, and found by no reader of the chain, so no client is
    /// told its own credentials were refused when the server's were.
    #[cfg(feature = "middleware")]
    #[test]
    fn a_problem_another_middleware_answers_with_is_answered_opaquely() {
        let unauthenticated = Problem::new(401, nest_rs_core::code::UNAUTHENTICATED);
        let failed = ReqwestError::from(reqwest_middleware::Error::middleware(unauthenticated));
        assert_eq!(failed.to_problem(), None);
        assert_eq!(find_in_chain::<Problem>(&failed), None);
    }

    /// A token fetch the client's policy refused, under a sentence quoting
    /// where it was sent and handing out the refusal's own source, the level
    /// it holds skipped: the marked problem.
    #[cfg(feature = "middleware")]
    #[derive(Debug)]
    struct TokenRefused(Refused);

    #[cfg(feature = "middleware")]
    impl fmt::Display for TokenRefused {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("token fetch to https://idp.example/token?client_secret=s3cr3t refused")
        }
    }

    #[cfg(feature = "middleware")]
    impl Error for TokenRefused {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.0.source()
        }
    }

    /// A refusal of the client's policy is handed on as its problem alone:
    /// every link above it, a middleware's own sentence quoting an address
    /// among them, is told with that address cut to its origin, never handed
    /// out as it is.
    #[cfg(feature = "middleware")]
    #[test]
    fn a_refusal_beneath_a_middlewares_own_sentence_is_handed_on_that_sentence_told() {
        enum Unsent {}
        let marked = nest_rs_core::__private::MarkedProblem::new::<Unsent>(open());
        let failed = ReqwestError::from(reqwest_middleware::Error::middleware(TokenRefused(
            Refused(marked),
        )));
        for printed in [nest_rs_testing::printed(&failed), format!("{failed:?}")] {
            assert!(!printed.contains("s3cr3t"), "{printed}");
            assert!(!printed.contains("/token"), "{printed}");
        }
        assert_eq!(find_in_chain::<Problem>(&failed), Some(&open()));
        assert_eq!(failed.to_problem(), Some(open()));
    }

    /// A middleware's own error keeping the refusal's error as its source, the
    /// level it holds kept, as an `anyhow` context over it does.
    #[cfg(feature = "middleware")]
    #[derive(Debug)]
    struct Above(Refused);

    #[cfg(feature = "middleware")]
    impl fmt::Display for Above {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("fetching the token failed")
        }
    }

    #[cfg(feature = "middleware")]
    impl Error for Above {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    /// Levels beneath a middleware's own error, the refusal's problem is the
    /// link handed out, never the error holding it, and it is said once.
    #[cfg(feature = "middleware")]
    #[test]
    fn a_refusal_levels_beneath_a_middlewares_error_is_handed_out_alone() {
        enum Unsent {}
        let marked = nest_rs_core::__private::MarkedProblem::new::<Unsent>(open());
        let held = Above(Refused(marked));
        let failed = ReqwestError::from(reqwest_middleware::Error::middleware(held));
        assert_eq!(failed.to_problem(), Some(open()));
        assert_eq!(
            nest_rs_core::error_message(&failed),
            format!(
                "the request failed: fetching the token failed: the circuit breaker is open: {}",
                open()
            )
        );
    }

    /// A token fetch a middleware sent, failed on the `401` it was answered.
    #[cfg(feature = "middleware")]
    #[derive(Debug)]
    struct Fetching(Problem);

    #[cfg(feature = "middleware")]
    impl fmt::Display for Fetching {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("fetching the token failed")
        }
    }

    #[cfg(feature = "middleware")]
    impl Error for Fetching {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    /// Beneath reqwest-middleware's error, core's search for what to answer —
    /// which every edge and the queue read — finds a policy's refusal alone,
    /// the error bare or held inside I/O errors, as a reader over a body's
    /// stream holds it: the `401` a middleware's own fetch was answered is no
    /// answer of the request's.
    #[cfg(feature = "middleware")]
    #[test]
    fn beneath_reqwest_middlewares_error_a_search_answers_a_refusal_alone() {
        let fetch = || {
            reqwest_middleware::Error::middleware(Fetching(Problem::new(
                401,
                nest_rs_core::code::UNAUTHENTICATED,
            )))
        };
        let held = |error: reqwest_middleware::Error| -> Box<dyn Error + Send + Sync> {
            Box::new(std::io::Error::other(error))
        };
        let rewrapped = |error: reqwest_middleware::Error| -> Box<dyn Error + Send + Sync> {
            Box::new(std::io::Error::other(std::io::Error::other(error)))
        };
        let bare: Box<dyn Error + Send + Sync> = Box::new(fetch());
        for failed in [bare, held(fetch()), rewrapped(fetch())] {
            assert_eq!(find_in_chain::<Problem>(&*failed), None, "{failed:?}");
        }
        for refused in [
            held(refused_by_the_clients_policy()),
            rewrapped(refused_by_the_clients_policy()),
        ] {
            assert_eq!(find_in_chain::<Problem>(&*refused), Some(&open()));
        }
    }

    /// A status a middleware's own request was answered — a token fetch sent
    /// with `?`, which reqwest-middleware carries as its `Reqwest` — is no
    /// status of the request: the error says none, and that status beneath it
    /// by its code.
    #[cfg(feature = "middleware")]
    #[test]
    fn a_status_a_middlewares_own_request_was_answered_is_none_of_the_requests() {
        let refused = answer(401, None).error_for_status().expect_err("a 401");
        let failed = ReqwestError::from(reqwest_middleware::Error::Reqwest(refused));
        assert_eq!(failed.status(), None);
        assert_eq!(kept_url(&failed), None);
        assert_eq!(failed.to_string(), "the request failed");
        assert_eq!(
            nest_rs_core::error_message(&failed),
            "the request failed: HTTP status client error (401)"
        );
        let printed = nest_rs_testing::printed(&failed);
        assert!(holds_no_url(&printed), "{printed}");
    }

    /// What a URL a request below is sent to carries past its origin.
    #[cfg(feature = "middleware")]
    const SENT: &str = "s3cr3t";

    /// What `#[error(transparent)]` expands to: reqwest's sentence as its own,
    /// and reqwest's cause as its source, so the reqwest error is no link of
    /// its chain.
    #[cfg(feature = "middleware")]
    #[derive(Debug)]
    struct HandedOn(reqwest::Error);

    #[cfg(feature = "middleware")]
    impl fmt::Display for HandedOn {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            fmt::Display::fmt(&self.0, f)
        }
    }

    #[cfg(feature = "middleware")]
    impl Error for HandedOn {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.0.source()
        }
    }

    /// An error saying its sentence over the source it names, as `#[source]`
    /// makes of a field: the field, bare or the pointer sharing it, handed out
    /// as the link.
    #[cfg(feature = "middleware")]
    #[derive(Debug)]
    struct Naming<S>(&'static str, S);

    #[cfg(feature = "middleware")]
    impl<S> fmt::Display for Naming<S> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    #[cfg(feature = "middleware")]
    impl<S: Error + 'static> Error for Naming<S> {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.1)
        }
    }

    /// reqwest's own error, refused before it is sent: nothing listens, and
    /// nothing is asked of the network.
    #[cfg(feature = "middleware")]
    async fn unsent() -> reqwest::Error {
        reqwest::Client::new()
            .get(format!("ftp://files.example/{SENT}?token={SENT}"))
            .send()
            .await
            .expect_err("no HTTP scheme")
    }

    /// A client trusting `authority` alone.
    #[cfg(feature = "middleware")]
    fn trusting(authority: &nest_rs_testing::TestAuthority) -> reqwest::Client {
        let trusted =
            reqwest::Certificate::from_pem(authority.pem().as_bytes()).expect("the authority");
        reqwest::Client::builder()
            .tls_certs_only([trusted])
            .build()
            .expect("a client")
    }

    /// What a peer answering `503` makes of `error_for_status`: reqwest's
    /// error for a status, whose sentence quotes the phrase the peer wrote.
    #[cfg(feature = "middleware")]
    async fn answered_503() -> reqwest::Error {
        use nest_rs_testing::{HttpsPeer, PeerAnswer, TestAuthority};

        let authority = TestAuthority::new();
        let peer =
            HttpsPeer::answering(&authority.server(&["127.0.0.1"]), [PeerAnswer::status(503)])
                .await;
        let error = trusting(&authority)
            .get(peer.url(&format!("/parcels/{SENT}")))
            .send()
            .await
            .expect("the peer answers")
            .error_for_status()
            .expect_err("a 503");
        assert!(
            error.to_string().contains("(503 Answer)"),
            "reqwest's own sentence quotes the peer's phrase: {error}"
        );
        error
    }

    /// reqwest's error for a peer presenting another name's certificate,
    /// whose cause is rustls's, naming the certificate's own names.
    #[cfg(feature = "middleware")]
    async fn another_names() -> reqwest::Error {
        use nest_rs_testing::{HttpsPeer, PeerAnswer, TestAuthority};

        let authority = TestAuthority::new();
        let peer = HttpsPeer::answering(
            &authority.server(&["ledger.internal"]),
            [PeerAnswer::status(200)],
        )
        .await;
        let error = trusting(&authority)
            .get(peer.url(&format!("/parcels/{SENT}?token={SENT}")))
            .send()
            .await
            .expect_err("not this host's certificate");
        assert!(
            format!("{error:?}").contains("ledger.internal"),
            "its cause names the certificate's names: {error:?}"
        );
        error
    }

    /// What every reader says of the `ReqwestError` a middleware's own
    /// `failure` makes, which no reader prints past a URL's origin, nor the
    /// phrase a peer wrote after a status's code.
    #[cfg(feature = "middleware")]
    fn said_of<E: Error + Send + Sync + 'static>(failure: E) -> String {
        let failed = ReqwestError::from(reqwest_middleware::Error::middleware(failure));
        for printed in [nest_rs_testing::printed(&failed), format!("{failed:?}")] {
            assert!(!printed.contains(SENT), "{printed}");
            assert!(!printed.contains("503 Answer"), "{printed}");
        }
        nest_rs_core::error_message(&failed)
    }

    /// A middleware's own failure is told as a resilience policy's lines tell
    /// one: a status reqwest's sentence says by its code, never the phrase the
    /// dependency wrote, and a URL by its origin, whether the failure hands
    /// reqwest's sentence on as its own or names reqwest's error as its source
    /// — bare, behind the pointer sharing it, inside the I/O error a reader
    /// over a body makes of it — which this crate's `SafeLink` says.
    #[cfg(feature = "middleware")]
    #[tokio::test]
    async fn a_middlewares_failure_is_told_as_a_policys_lines_tell_it() {
        const CAUSE: &str =
            "error sending request: invalid peer certificate: certificate not valid for name";
        assert_eq!(
            said_of(HandedOn(answered_503().await)),
            "the request failed: HTTP status server error (503)"
        );
        assert_eq!(
            said_of(HandedOn(answered_503().await.without_url())),
            "the request failed: HTTP status server error (503)"
        );
        assert_eq!(
            said_of(Naming("the tracker failed", answered_503().await)),
            "the request failed: the tracker failed: HTTP status server error (503)"
        );
        assert_eq!(
            said_of(HandedOn(unsent().await)),
            "the request failed: builder error for url (ftp://files.example): URL scheme is not \
             allowed"
        );
        assert_eq!(
            said_of(Naming("the tracker failed", another_names().await)),
            format!("the request failed: the tracker failed: {CAUSE}")
        );
        assert_eq!(
            said_of(Naming(
                "the tracker failed",
                Arc::new(another_names().await)
            )),
            format!("the request failed: the tracker failed: {CAUSE}")
        );
        assert_eq!(
            said_of(Naming(
                "the download failed",
                std::io::Error::other(another_names().await)
            )),
            format!("the request failed: the download failed: {CAUSE}")
        );
    }

    /// A middleware's own sentence quoting reqwest's `Debug` of a status error
    /// — `{:?}`, as a token fetch failing writes it — is said without the
    /// reason phrase the peer wrote, by every reader of the chain.
    #[cfg(feature = "middleware")]
    #[tokio::test]
    async fn a_reason_phrase_a_middlewares_own_sentence_quotes_by_debug_is_cut() {
        let quoted = format!("the token fetch failed: {:?}", answered_503().await);
        assert!(
            quoted.contains(r#"ReasonPhrase(b"Answer")"#),
            "reqwest's own `Debug` quotes the peer's phrase: {quoted}"
        );
        let failed = ReqwestError::from(reqwest_middleware::Error::middleware(
            std::io::Error::other(quoted),
        ));
        for printed in [nest_rs_testing::printed(&failed), format!("{failed:?}")] {
            assert!(!printed.contains("Answer"), "{printed}");
            assert!(printed.contains("ReasonPhrase(..)"), "{printed}");
            assert!(!printed.contains(SENT), "{printed}");
        }
    }
}
