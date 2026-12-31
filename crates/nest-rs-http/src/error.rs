//! Every error type of the HTTP edge: the vocabulary's ([`BodyError`],
//! [`HttpError`], [`ResponseError`]), the route grammar's
//! ([`RouteTemplateError`]), the browser-origin check's ([`OriginRefused`])
//! and its origin list's, the WebSocket handshake's and the header binding's.

use std::borrow::Cow;
use std::error::Error;
use std::fmt;
use std::time::Duration;

use http::{Extensions, StatusCode, Version};

use nest_rs_config::Namespaced as _;
use nest_rs_core::__private::{
    KeptCause, Withheld, find_in_chain, held_by_io, kept_links, link_as,
};
use nest_rs_core::{DecodeError, Problem, ServedAddress, ToProblem, code};
use nest_rs_guards::Denial;

use crate::HttpConfig;
use crate::endpoint_guards::NO_GUARD_REMEDY;
use crate::guard_stage::denial_response;
use crate::headers::one_of;
use crate::origin::OriginScheme;
use crate::problem::{ProblemDetails, problem_response, refusal_response, status_of};
use crate::response::{IntoResponse, Response};

/// Any error, boxed: a body's, or the cause an [`HttpError`] carries.
pub(crate) type BoxError = Box<dyn Error + Send + Sync>;

/// `std::result::Result` whose error defaults to [`HttpError`]: what an
/// endpoint, a handler and an extractor answer with.
///
/// ```
/// use nest_rs_http::{HttpError, Result, StatusCode};
///
/// fn find(id: u64) -> Result<&'static str> {
///     if id == 1 { Ok("ada") } else { Err(HttpError::from_status(StatusCode::NOT_FOUND)) }
/// }
///
/// assert_eq!(find(2).unwrap_err().status(), StatusCode::NOT_FOUND);
/// ```
pub type Result<T, E = HttpError> = std::result::Result<T, E>;

/// Why a body read stopped. A variant names the bound it crossed, never the
/// bytes it read.
///
/// ```
/// use nest_rs_http::{BodyError, ResponseError, StatusCode};
///
/// let refused = BodyError::TooLarge { limit: 1024 };
/// assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
/// assert_eq!(refused.to_string(), "the body is larger than 1024 bytes");
/// ```
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    /// The body is larger than the bound it was read under: `413`.
    #[error("the body is larger than {limit} bytes")]
    TooLarge {
        /// The bound, in bytes.
        limit: usize,
    },
    /// No part of the body arrived within the bound: `408`.
    #[error("no part of the body arrived for {after:?}")]
    Stalled {
        /// How long the read waited.
        after: Duration,
    },
    /// The body was taken before: a handler-signature mistake, `500`.
    #[error("the request body was already read")]
    AlreadyTaken,
    /// The body is not UTF-8 text: `400`.
    #[error("the body is not valid UTF-8")]
    NotUtf8,
    /// The peer reset the connection or the stream failed: `400`.
    #[error("the body stream failed")]
    Io(#[source] std::io::Error),
}

impl ResponseError for BodyError {
    fn status(&self) -> StatusCode {
        match self {
            Self::TooLarge { .. } => StatusCode::PAYLOAD_TOO_LARGE,
            Self::Stalled { .. } => StatusCode::REQUEST_TIMEOUT,
            Self::AlreadyTaken => StatusCode::INTERNAL_SERVER_ERROR,
            Self::NotUtf8 | Self::Io(_) => StatusCode::BAD_REQUEST,
        }
    }

    fn as_response(&self) -> Response {
        refusal_response(self.status(), self)
    }
}

/// The answer owed where `failure` is, at bottom, the request's own body that
/// could not be read: its `413`, `408` or `400`, which says nothing of what
/// holds it. Looked for past an opaque cause, as [`kept_links`] reads one.
///
/// The edge's wrapper holds that body's [`BodyError`] in an `io::Error`; one
/// held by anything else is another body's, an upstream's, and answers nothing.
pub(crate) fn body_refusal(failure: &(dyn Error + 'static)) -> Option<Response> {
    kept_links(failure).find_map(|link| {
        if let Some(refused) = link_as::<MultipartError>(link) {
            return Some(refused.as_response());
        }
        Some(link_as::<BodyError>(held_by_io(link)?)?.as_response())
    })
}

/// An error that builds its own HTTP answer, so `?` on it answers its status.
///
/// A domain error implements [`ToProblem`] instead, its one mapping on every
/// edge, which makes it a `ResponseError` answering the problem it says: a
/// route returning it answers that problem, and so does `?` on it where a body
/// answers an [`HttpError`]. This trait is for an answer that is no problem —
/// another protocol's (RFC 6749 §5.2's token error), a challenge, a response of
/// its own — and for the edge's own refusals ([`BodyError`]).
///
/// Rendering it files nothing: what a `5xx` answer keeps from the client of
/// its chain is filed by the edge, once the answer is final, by the status it
/// went out with.
///
/// ```
/// use nest_rs_http::{HttpError, IntoResponse, Json, Response, ResponseError, StatusCode};
///
/// #[derive(Debug, thiserror::Error)]
/// #[error("the grant is invalid")]
/// struct InvalidGrant;
///
/// impl ResponseError for InvalidGrant {
///     fn status(&self) -> StatusCode {
///         StatusCode::BAD_REQUEST
///     }
///
///     fn as_response(&self) -> Response {
///         let body = serde_json::json!({ "error": "invalid_grant" });
///         (self.status(), Json(body)).into_response()
///     }
/// }
///
/// let error = HttpError::from(InvalidGrant);
/// assert_eq!(error.status(), StatusCode::BAD_REQUEST);
/// assert!(error.is::<InvalidGrant>());
/// ```
///
/// An error maps to the wire once: a [`ToProblem`] error is a `ResponseError`
/// through its problem already, so a second mapping of it does not compile.
///
/// ```compile_fail,E0119
/// use nest_rs_core::{Problem, ToProblem, code};
/// use nest_rs_http::{ResponseError, StatusCode};
///
/// #[derive(Debug, thiserror::Error)]
/// #[error("the order is already paid")]
/// struct AlreadyPaid;
///
/// impl ToProblem for AlreadyPaid {
///     fn to_problem(&self) -> Option<Problem> {
///         Some(Problem::new(409, code::CONFLICT))
///     }
/// }
///
/// impl ResponseError for AlreadyPaid {
///     fn status(&self) -> StatusCode {
///         StatusCode::BAD_REQUEST
///     }
/// }
/// ```
pub trait ResponseError {
    /// The status this error answers.
    fn status(&self) -> StatusCode;

    /// The response this error answers: by default its status's RFC 9457
    /// problem document, with no `detail`. An error's `Display` is the
    /// operator's, never the client's: a sentence for the client is written
    /// here, or as a [`Problem`]'s through [`ToProblem`].
    fn as_response(&self) -> Response
    where
        Self: Error + Send + Sync + Sized + 'static,
    {
        ProblemDetails::from_status(self.status()).into_response()
    }
}

/// A [`ToProblem`] error — a [`Problem`] among them — answers the problem it
/// says: its status, and its document with its `type`, `title` and `code`
/// member, its `detail` and field map on a `4xx`, and its `Retry-After` — or,
/// when it says none, the opaque `500`, or the body's own refusal where what
/// failed is reading the request's body. So `?` on one in a body answering an
/// [`HttpError`] answers it, as a route returning it does, and the error stays
/// the cause, for an exception filter and for the operator: the chain a `5xx`
/// answer withholds is filed once the answer is final, as on every edge.
///
/// ```
/// use nest_rs_core::{Problem, ToProblem, code};
/// use nest_rs_http::{HttpError, StatusCode};
///
/// #[derive(Debug, thiserror::Error)]
/// #[error("the order is already paid")]
/// struct AlreadyPaid;
///
/// impl ToProblem for AlreadyPaid {
///     fn to_problem(&self) -> Option<Problem> {
///         Some(Problem::new(409, code::CONFLICT).with_detail(self.to_string()))
///     }
/// }
///
/// let error = HttpError::from(AlreadyPaid);
/// assert_eq!(error.status(), StatusCode::CONFLICT);
/// assert!(error.is::<AlreadyPaid>());
///
/// let problem = HttpError::from(Problem::new(409, code::CONFLICT));
/// assert_eq!(problem.status(), StatusCode::CONFLICT);
/// ```
impl<E: ToProblem> ResponseError for E {
    fn status(&self) -> StatusCode {
        match self.to_problem() {
            Some(problem) => status_of(&problem),
            None => body_refusal(self).map_or(StatusCode::INTERNAL_SERVER_ERROR, |refusal| {
                refusal.status()
            }),
        }
    }

    fn as_response(&self) -> Response {
        match self.to_problem() {
            Some(problem) => problem_response(&problem),
            None => body_refusal(self).unwrap_or_else(|| {
                ProblemDetails::from_status(StatusCode::INTERNAL_SERVER_ERROR).into_response()
            }),
        }
    }
}

/// An HTTP failure: a status, the error that caused it, and typed extensions
/// copied onto the response it renders.
///
/// It answers an RFC 9457 problem document unless it holds a ready response or
/// a [`ResponseError`] that renders its own; its cause stays reachable by
/// [`downcast_ref`](Self::downcast_ref) and as its
/// [`source`](std::error::Error::source), for the log. What a `5xx` answer
/// keeps from the client of it is filed once that answer is rendered.
///
/// ```
/// use nest_rs_http::{HttpError, StatusCode};
///
/// let error = HttpError::new(std::fmt::Error, StatusCode::BAD_REQUEST);
/// assert_eq!(error.status(), StatusCode::BAD_REQUEST);
/// assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
/// ```
pub struct HttpError(Box<Repr>);

struct Repr {
    status: StatusCode,
    cause: Cause,
    extensions: Extensions,
    /// The chain `.opaque()` keeps for the operator, which no answer carries.
    withheld: Option<Withheld>,
    /// The failure it says, for who answers nobody.
    failure: Option<BoxError>,
}

nest_rs_core::inventory::submit! { KeptCause::new(failure_kept) }

/// The failure `.opaque()` kept beneath `link`.
fn failure_kept<'e>(link: &'e (dyn Error + 'static)) -> Option<&'e (dyn Error + 'static)> {
    let failure = link.downcast_ref::<HttpError>()?.0.failure.as_deref()?;
    Some(failure)
}

/// How an error rendering itself answers on the wire, from a borrow.
type RenderTyped = fn(&BoxError, StatusCode) -> Response;

enum Cause {
    /// Nothing beneath the status.
    Status,
    /// A response answered as it is.
    Response(Response),
    /// An error kept for the operator beneath its status's problem document.
    Error(BoxError),
    /// An error rendering itself: a [`ResponseError`] by its own
    /// `as_response`, a [`ToProblem`] error by the problem it says.
    Typed {
        error: BoxError,
        render: RenderTyped,
    },
}

impl Cause {
    /// The response this cause answers at `status`, from a borrow: a ready
    /// response, which only its owner renders, answers its status's problem.
    fn rendered(&self, status: StatusCode) -> Response {
        match self {
            Cause::Typed { error, render } => render(error, status),
            Cause::Error(_) | Cause::Status | Cause::Response(_) => {
                ProblemDetails::from_status(status).into_response()
            }
        }
    }
}

impl HttpError {
    /// `source` answering `status`'s problem document: `source` is kept as
    /// the cause, and its `Display` never reaches the client. Behind a `5xx`
    /// the edge files it for the operator; behind a `4xx` nothing does, and
    /// an exception filter alone reads it. A sentence for the client is a
    /// [`Problem`]'s [`with_detail`](Problem::with_detail).
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// let refused = std::io::Error::other("the ledger at 10.0.0.3 refused");
    /// let error = HttpError::new(refused, StatusCode::BAD_GATEWAY);
    /// assert!(error.is::<std::io::Error>());
    /// ```
    pub fn new(source: impl Error + Send + Sync + 'static, status: StatusCode) -> Self {
        Self::with(status, Cause::Error(Box::new(source)))
    }

    /// A bare `status`, with nothing beneath it.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// let error = HttpError::from_status(StatusCode::NOT_FOUND);
    /// assert_eq!(error.to_string(), "404 Not Found");
    /// ```
    pub fn from_status(status: StatusCode) -> Self {
        Self::with(status, Cause::Status)
    }

    /// A ready `response`, answered as it is.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, Response, StatusCode};
    ///
    /// let teapot = Response::builder().status(StatusCode::IM_A_TEAPOT).finish();
    /// let error = HttpError::from_response(teapot);
    /// assert_eq!(error.into_response().status(), StatusCode::IM_A_TEAPOT);
    /// ```
    pub fn from_response(response: Response) -> Self {
        Self::with(response.status(), Cause::Response(response))
    }

    /// The opaque `500` a route's error answers when it neither says a problem
    /// nor renders itself — an `anyhow` chain among them: what the chain
    /// carries is read for a [`Denial`] and a [`Problem`], then for the request's own
    /// body that could not be read, and the rest is filed, never answered.
    pub(crate) fn failed(error: BoxError) -> Self {
        Self::with(StatusCode::INTERNAL_SERVER_ERROR, Cause::Error(error))
    }

    fn with(status: StatusCode, cause: Cause) -> Self {
        Self(Box::new(Repr {
            status,
            cause,
            extensions: Extensions::new(),
            withheld: None,
            failure: None,
        }))
    }

    /// This error, keeping `failure` from its client for the operator: what a
    /// `5xx` answer of it files in place of its own chain.
    pub(crate) fn withholding(mut self, failure: BoxError) -> Self {
        self.0.withheld = Some(Withheld::Failed(nest_rs_core::error_message(&*failure)));
        self.0.failure = Some(failure);
        self
    }

    /// The status this error answers.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// assert_eq!(HttpError::from_status(StatusCode::GONE).status(), StatusCode::GONE);
    /// ```
    pub fn status(&self) -> StatusCode {
        self.0.status
    }

    /// Whether the cause is a `T`.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// let error = HttpError::new(std::fmt::Error, StatusCode::BAD_REQUEST);
    /// assert!(error.is::<std::fmt::Error>());
    /// assert!(!error.is::<std::io::Error>());
    /// ```
    pub fn is<T: Error + Send + Sync + 'static>(&self) -> bool {
        self.downcast_ref::<T>().is_some()
    }

    /// The cause, when it is a `T`.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// let error = HttpError::new(std::fmt::Error, StatusCode::BAD_REQUEST);
    /// assert_eq!(error.downcast_ref::<std::fmt::Error>(), Some(&std::fmt::Error));
    /// ```
    pub fn downcast_ref<T: Error + Send + Sync + 'static>(&self) -> Option<&T> {
        match &self.0.cause {
            Cause::Error(error) | Cause::Typed { error, .. } => error.downcast_ref::<T>(),
            Cause::Status | Cause::Response(_) => None,
        }
    }

    /// The cause itself when it is a `T`, otherwise this error back.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// let error = HttpError::new(std::fmt::Error, StatusCode::BAD_REQUEST);
    /// let error = error.downcast::<std::io::Error>().unwrap_err();
    /// assert_eq!(error.downcast::<std::fmt::Error>().ok(), Some(std::fmt::Error));
    /// ```
    pub fn downcast<T: Error + Send + Sync + 'static>(mut self) -> std::result::Result<T, Self> {
        self.0.cause = match std::mem::replace(&mut self.0.cause, Cause::Status) {
            Cause::Error(error) => match error.downcast::<T>() {
                Ok(cause) => return Ok(*cause),
                Err(error) => Cause::Error(error),
            },
            Cause::Typed { error, render } => match error.downcast::<T>() {
                Ok(cause) => return Ok(*cause),
                Err(error) => Cause::Typed { error, render },
            },
            other => other,
        };
        Err(self)
    }

    /// Values copied onto the response this error renders, each replacing the
    /// response's own value of its type.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// #[derive(Clone)]
    /// struct Retryable;
    ///
    /// let mut error = HttpError::from_status(StatusCode::SERVICE_UNAVAILABLE);
    /// error.extensions_mut().insert(Retryable);
    /// assert!(error.extensions().get::<Retryable>().is_some());
    /// assert!(error.into_response().extensions().get::<Retryable>().is_some());
    /// ```
    pub fn extensions(&self) -> &Extensions {
        &self.0.extensions
    }

    /// The extensions, to add to: see [`extensions`](Self::extensions).
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode};
    ///
    /// let mut error = HttpError::from_status(StatusCode::UNAUTHORIZED);
    /// error.extensions_mut().insert(7_u8);
    /// assert_eq!(error.extensions().get::<u8>(), Some(&7));
    /// ```
    pub fn extensions_mut(&mut self) -> &mut Extensions {
        &mut self.0.extensions
    }

    /// The response this error answers: a ready response as it is, a
    /// [`ResponseError`]'s own rendering, otherwise its status's RFC 9457
    /// problem document with no `detail`, whatever the status — a sentence for
    /// the client is a [`Problem`]'s [`with_detail`](Problem::with_detail),
    /// never a cause's `Display`. The extensions are copied on last. What a
    /// `5xx` answer keeps from the client of it is filed at once, naming no
    /// route: the edge renders a handler's error itself, and names the route
    /// it answers.
    ///
    /// ```
    /// use nest_rs_http::{HttpError, StatusCode, header};
    ///
    /// let response = HttpError::from_status(StatusCode::NOT_FOUND).into_response();
    /// assert_eq!(response.headers()[header::CONTENT_TYPE], "application/problem+json");
    /// ```
    pub fn into_response(mut self) -> Response {
        let response = self.take_rendered();
        if let Some(withheld) = self.withheld_behind(response.status()) {
            file(withheld, ServedAddress::default());
        }
        response
    }

    /// The response [`into_response`](Self::into_response) renders, filing
    /// nothing: a ready response and the extensions are taken, leaving the
    /// status and the chain.
    fn take_rendered(&mut self) -> Response {
        let mut response = match std::mem::replace(&mut self.0.cause, Cause::Status) {
            Cause::Response(response) => response,
            cause => {
                let response = cause.rendered(self.0.status);
                self.0.cause = cause;
                response
            }
        };
        response
            .extensions_mut()
            .extend(std::mem::take(&mut self.0.extensions));
        response
    }
}

impl HttpError {
    /// The response this error answers where no route is at hand to name, as
    /// [`rendered_kept`](Self::rendered_kept) renders it, what a `5xx` answer of
    /// it withholds filed naming none: a layer outside the edge answers through
    /// it an `Err` the edge, rendering its own, never hands it.
    pub(crate) fn answer(self) -> Response {
        let (response, error) = self.rendered_kept();
        if let Some(withheld) = error.withheld_behind(response.status()) {
            file(withheld, ServedAddress::default());
        }
        response
    }

    /// The response this error answers at the edge, for the request `at`
    /// addresses, of `version`: as [`into_response`](Self::into_response) renders
    /// it, except that a [`Problem`] its cause carries answers its own document,
    /// as does a [`Denial`] where no status was stated, and an interim status
    /// the opaque `500`; the chain a `5xx` answer withholds is filed once at
    /// `error`, at `warn` behind a `503`, naming the route.
    pub(crate) fn answer_at(self, at: ServedAddress<'_>, version: Version) -> Response {
        let (response, withheld) = self.rendered_final(version);
        if let Some(withheld) = withheld {
            file(withheld, at);
        }
        response
    }

    /// The final response this error answers a request of `version`, and what it
    /// keeps from the client: an interim status is refused first
    /// ([`refuse_interim`](crate::site::refuse_interim)), so the chain is judged
    /// by the status that goes out.
    fn rendered_final(self, version: Version) -> (Response, Option<Withheld>) {
        let (mut response, error) = self.rendered_kept();
        crate::site::refuse_interim(&mut response, version);
        let withheld = error.withheld_behind(response.status());
        (response, withheld)
    }

    /// The response this error answers, as [`answer_at`](Self::answer_at)
    /// renders it but filing nothing, and the error to keep beside it: itself,
    /// a ready response it held taken. Whoever answers last files what the
    /// client was not told ([`withheld_behind`](Self::withheld_behind)).
    pub(crate) fn rendered_kept(mut self) -> (Response, HttpError) {
        match self.0.cause {
            Cause::Response(_) => (self.take_rendered(), self),
            _ => (self.rendered_ref(), self),
        }
    }

    /// This error rendered now, for a request of `version`, as
    /// [`answer_at`](Self::answer_at) renders it, filing nothing: a ready
    /// response keeping the chain its answer withholds, for the edge to answer
    /// as it is and file naming the route. A site renders
    /// it while the unit of work it failed in is ambient, which the edge answers
    /// after: a cancelled statement's problem reads its wait off that unit's pool.
    pub(crate) fn prerendered(self, version: Version) -> Self {
        let (response, withheld) = self.rendered_final(version);
        let mut rendered = Self::from_response(response);
        rendered.0.withheld = withheld;
        rendered
    }

    /// The response [`answer_at`](Self::answer_at) renders, from a borrow,
    /// filing nothing. A denial, and the request's own body that could not be
    /// read, are answered behind a `500` alone, which nobody chose: any other
    /// status is the handler's answer.
    pub(crate) fn rendered_ref(&self) -> Response {
        let chain = self.chain();
        let unchosen = chain.filter(|_| self.0.status == StatusCode::INTERNAL_SERVER_ERROR);
        let denial = unchosen.and_then(find_in_chain::<Denial>);
        let problem = chain.and_then(find_in_chain::<Problem>);
        let mut response = match (denial, problem) {
            (Some(denial), _) => denial_response(denial),
            (None, Some(problem)) => problem_response(problem),
            (None, None) => unchosen
                .or_else(|| self.opaque_failure())
                .and_then(body_refusal)
                .unwrap_or_else(|| self.0.cause.rendered(self.0.status)),
        };
        response.extensions_mut().extend(self.0.extensions.clone());
        response
    }

    /// What a `status` answer keeps from the client of this error: the chain
    /// `.opaque()` kept, this error's or one its cause holds, at the level a
    /// `5xx` files it; otherwise the chain it carries behind a `5xx` — an error
    /// rendering itself too, whatever it rendered — unless that is a bare
    /// [`Problem`], or a [`ProblemDetails`] rendering itself, which answers all
    /// it holds. A status alone and a ready response carry none.
    pub(crate) fn withheld_behind(&self, status: StatusCode) -> Option<Withheld> {
        if let Some(kept) = kept_in(self) {
            return nest_rs_core::__private::withheld_over(
                status.as_u16(),
                self,
                Some(kept.clone()),
            );
        }
        let chain: &(dyn Error + 'static) = match &self.0.cause {
            Cause::Typed { error, .. } if error.is::<ProblemDetails>() => return None,
            Cause::Typed { error, .. } => &**error,
            _ => self.chain()?,
        };
        if link_as::<Problem>(chain).is_some() {
            return None;
        }
        Withheld::behind(status.as_u16(), chain)
    }

    /// What `.opaque()` kept where a ready response answers it, which a borrow
    /// cannot hand on.
    fn opaque_failure(&self) -> Option<&(dyn Error + 'static)> {
        let failure = self.0.failure.as_deref()?;
        matches!(self.0.cause, Cause::Response(_)).then_some(failure)
    }

    /// The error chain this error renders from, when it is one the edge reads:
    /// an error rendering itself says its own answer, so its chain is never
    /// read for a [`Problem`].
    fn chain(&self) -> Option<&(dyn Error + 'static)> {
        match &self.0.cause {
            Cause::Error(error) => Some(&**error),
            Cause::Status | Cause::Response(_) | Cause::Typed { .. } => None,
        }
    }
}

/// The chain an [`HttpError`] in `error`'s chain kept for the operator
/// (`.opaque()`'s), `error` itself first — an `anyhow` chain a `?` built over
/// it among them.
fn kept_in<'e>(error: &'e (dyn Error + 'static)) -> Option<&'e Withheld> {
    std::iter::successors(Some(error), |&link| link.source())
        .filter_map(|link| link.downcast_ref::<HttpError>())
        .find_map(|error| error.0.withheld.as_ref())
}

/// What a `status` answer to `error`, a failure the edge answers, keeps from
/// the client: an [`HttpError`]'s by its own reading, else the chain an error
/// in it kept (`.opaque()`'s), else its whole chain behind a `5xx` unless it is
/// a bare [`Problem`].
pub(crate) fn withheld_behind(
    error: &(dyn Error + 'static),
    status: StatusCode,
) -> Option<Withheld> {
    match error.downcast_ref::<HttpError>() {
        Some(error) => error.withheld_behind(status),
        None => {
            nest_rs_core::__private::withheld_over(status.as_u16(), error, kept_in(error).cloned())
        }
    }
}

/// File what an answer withheld, naming the request `at` addresses as its
/// `http.request` line does: a failure at `error`, a `503` — the server unable
/// to serve the request in time — at `warn`.
pub(crate) fn file(withheld: Withheld, at: ServedAddress<'_>) {
    nest_rs_core::operation_log::record_cause(&tracing::Span::current(), withheld.said());
    match withheld {
        Withheld::Failed(said) => tracing::error!(
            target: crate::target::HTTP,
            verb = at.verb,
            path = at.path,
            error = %said,
            "request failed",
        ),
        Withheld::Unavailable(said) => tracing::warn!(
            target: crate::target::HTTP,
            verb = at.verb,
            path = at.path,
            error = %said,
            "request unavailable",
        ),
    }
}

/// A [`ResponseError`]'s own rendering, behind the box that erased its type.
fn render_typed<E>(error: &BoxError, status: StatusCode) -> Response
where
    E: ResponseError + Error + Send + Sync + 'static,
{
    match error.downcast_ref::<E>() {
        Some(error) => error.as_response(),
        // Unreachable: the box was filled with an `E` by `From<E>`.
        None => ProblemDetails::from_status(status).into_response(),
    }
}

impl fmt::Debug for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("HttpError");
        debug.field("status", &self.0.status);
        match &self.0.cause {
            Cause::Status => debug.field("cause", &"none"),
            Cause::Response(_) => debug.field("cause", &"a ready response"),
            Cause::Error(error) | Cause::Typed { error, .. } => debug.field("cause", error),
        };
        debug.finish()
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0.cause {
            Cause::Status | Cause::Response(_) => fmt::Display::fmt(&self.0.status, f),
            Cause::Error(error) | Cause::Typed { error, .. } => fmt::Display::fmt(error, f),
        }
    }
}

impl Error for HttpError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match &self.0.cause {
            Cause::Error(error) | Cause::Typed { error, .. } => Some(&**error),
            Cause::Status | Cause::Response(_) => None,
        }
    }
}

impl<E: ResponseError + Error + Send + Sync + 'static> From<E> for HttpError {
    fn from(error: E) -> Self {
        let status = error.status();
        Self::with(
            status,
            Cause::Typed {
                error: Box::new(error),
                render: render_typed::<E>,
            },
        )
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        HttpError::into_response(self)
    }
}

/// Why [`RouteTemplate::parse`](crate::RouteTemplate::parse) refuses a
/// template: the template, then the reason — the sentence `#[routes]` prints
/// after its site, word for word.
///
/// ```
/// use nest_rs_http::RouteTemplate;
///
/// let refused = RouteTemplate::parse("/files/*rest").unwrap_err();
/// assert_eq!(refused.template(), "/files/*rest");
/// assert_eq!(
///     refused.to_string(),
///     "`/files/*rest`: `*rest` is the 6.x catch-all syntax — write `/files/{*rest}`",
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{written}`: {refusal}")]
pub struct RouteTemplateError {
    written: String,
    refusal: TemplateRefusal,
}

impl RouteTemplateError {
    pub(crate) fn new(written: &str, refusal: TemplateRefusal) -> Self {
        Self {
            written: written.to_owned(),
            refusal,
        }
    }

    /// The template as it was written.
    pub fn template(&self) -> &str {
        &self.written
    }
}

/// What the route grammar refuses, worded as
/// `nest_rs_codegen::__private::RoutePath` words it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum TemplateRefusal {
    #[error("`:{name}` is the 6.x parameter syntax — write `{rewrite}`")]
    Parameter6x { name: String, rewrite: String },
    #[error("a `:` is the 6.x parameter syntax, and names none — a parameter is `{{name}}`")]
    UnnamedParameter6x,
    #[error("`{written}` is the 6.x catch-all syntax — write `{rewrite}`")]
    CatchAll6x { written: String, rewrite: String },
    #[error(
        "a route parameter carries no pattern — parse it with its type (`Path<u64>`) or a pipe"
    )]
    Pattern,
    #[error("`{{{inside}}}` ends its segment — a parameter reads up to the next `/`")]
    EndsItsSegment { inside: String },
    #[error("`{{{inside}}}` comes last — a catch-all takes the rest of the path")]
    ComesLast { inside: String },
    #[error("`{{}}` names no parameter — write `{{name}}`")]
    Unnamed,
    #[error("`{{*}}` names no catch-all — write `{{*rest}}`")]
    UnnamedCatchAll,
    #[error("a `{{` opens a parameter that no `}}` closes — a literal brace is `{{{{`")]
    Unclosed,
    #[error("a `}}` closes no parameter — a literal brace is `}}}}`")]
    Unopened,
    #[error(
        "it is mounted at one literal address, so it holds no parameter, no brace, and no `:`, \
         `*` or `<`"
    )]
    NotLiteral,
}

/// What the route table refuses at boot, each refusal naming who registered
/// what: the transport's `configure` fails with it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RouteError {
    /// A path outside the route grammar, or a template where one literal
    /// address is due.
    #[error("{owner} mounts {refused}")]
    Template {
        owner: String,
        refused: RouteTemplateError,
    },
    /// The global prefix outside the grammar.
    #[error("{owner} {refused}")]
    Prefix {
        owner: String,
        refused: RouteTemplateError,
    },
    /// Two owners of one exclusive namespace.
    #[error(
        "duplicate {kind} {template:?}: {first} and {owner} both mount there — a {kind} is its \
         exclusive namespace; {remedy}"
    )]
    Exclusive {
        kind: &'static str,
        template: String,
        first: String,
        owner: String,
        remedy: String,
    },
    /// Routes no guard identifying a caller covers and no `#[public]` opens,
    /// every one of them.
    #[error(
        "routes no guard identifying a caller covers and none marks `#[public]`: {routes} — a \
         route runs such a guard or is open on purpose; {NO_GUARD_REMEDY}"
    )]
    Unguarded { routes: String },
    /// Self-mounts declared gated that run no guard identifying a caller and
    /// carry no unit, every one of them.
    #[error(
        "self-mounts declared `Posture::Gated` that no guard identifying a caller covers: \
         {mounts} — a gated surface runs such a guard; declare the app's global pool \
         (`GlobalGuards<(...)>` in the providers of the module the app boots), or declare the \
         surface `Posture::Public` to open it on purpose. A guard that identifies no one, a rate \
         limit or one of your own declaring no `phase()`, covers nothing: declare its \
         `GuardPhase::Authentication` or `Authorization`"
    )]
    UnguardedMount { mounts: String },
    /// Two spellings of one address.
    #[error(
        "duplicate route path: {first} mounts {first_template:?} and {second} mounts \
         {second_template:?}, one address — an address is mounted once and each parameter \
         binds by its name; give each controller route a distinct full path"
    )]
    OneAddress {
        first: String,
        first_template: String,
        second: String,
        second_template: String,
    },
    /// A self-mount's path a controller already holds.
    #[error(
        "duplicate mount path {path:?}: controller {controller} and {label} endpoint {owner} both \
         mount there — a mount path is its owner's exclusive namespace; give each one a distinct \
         path"
    )]
    MountPath {
        path: String,
        controller: String,
        label: String,
        owner: String,
    },
    /// One address claimed by two registrants.
    #[error(
        "{second} registers {template:?}, which {first} already answers — an address is mounted \
         once, by one owner; give each one a distinct path"
    )]
    SharedAddress {
        template: String,
        first: String,
        second: String,
    },
    /// One method, or every method, registered twice at one address.
    #[error(
        "{owner} registers {template:?} twice for {method} — an address answers each method \
         once, and an address answering every method answers no other registration"
    )]
    Twice {
        owner: String,
        method: String,
        template: String,
    },
    /// A self-mount registering a path it did not declare.
    #[error(
        "{owner} registers {template:?}, which it does not declare — a self-mount answers at its \
         path, below it, and at what `also_mounts` declares ({declared}); declare the path with \
         `also_mounts`"
    )]
    Undeclared {
        owner: String,
        template: String,
        declared: String,
    },
    /// A site whose layers did not compose: it would run without one it
    /// declares, or with its guards out of phase order.
    #[error("{site} cannot mount: its layers do not compose")]
    Layers {
        site: String,
        #[source]
        source: BoxError,
    },
    /// The fallback's path outside the grammar.
    #[error("the router fallback {owner} answers at {refused}")]
    FallbackPath {
        owner: String,
        refused: RouteTemplateError,
    },
    /// The fallback under a prefix someone owns.
    #[error(
        "the router fallback {owner} answers at {path:?}, under {prefix:?}, which {prefix_owner} \
         owns: the route table claims everything there, so the fallback would answer nothing — \
         give it a path outside {prefix:?}"
    )]
    FallbackUnder {
        owner: String,
        path: String,
        prefix: String,
        prefix_owner: String,
    },
    /// Two fallbacks.
    #[error(
        "two router fallbacks: {first} and {second} — the router has one fallback, which answers \
         whatever nothing else claims; import one of them"
    )]
    TwoFallbacks { first: String, second: String },
    /// An address the router was handed twice: the table merges every
    /// spelling of one address before it compiles, so this is a defect.
    #[error("the router cannot mount {template:?} for {owner}: the table holds that address twice")]
    Router { template: String, owner: String },
}

/// A path parameter whose percent-decoded bytes are not UTF-8: said with its
/// name, never its value.
#[derive(Debug, thiserror::Error)]
#[error("the path parameter `{name}` is not UTF-8 once percent-decoded")]
pub(crate) struct PathParameterError {
    pub(crate) name: std::sync::Arc<str>,
}

impl ResponseError for PathParameterError {
    fn status(&self) -> StatusCode {
        StatusCode::BAD_REQUEST
    }

    fn as_response(&self) -> Response {
        refusal_response(self.status(), self)
    }
}

/// What [`Json`](crate::Json) refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum JsonError {
    /// No `Content-Type`, or one that is not JSON: `415`.
    #[error("{}", MediaType("`application/json` or a `+json` type"))]
    MediaType,
    /// The body is not the JSON the type reads: `400`, said where and without
    /// its value.
    #[error("{}", Located::of("JSON body", "JSON body at", .0))]
    Malformed(DecodeError),
}

impl ResponseError for JsonError {
    fn status(&self) -> StatusCode {
        match self {
            Self::MediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::Malformed(_) => StatusCode::BAD_REQUEST,
        }
    }

    fn as_response(&self) -> Response {
        refusal_response(self.status(), self)
    }
}

/// What [`Query`](crate::Query) refused: the query string is not what the type
/// reads, `400`, said by the parameter and without its value.
#[derive(Debug, thiserror::Error)]
#[error("{}", Located::of("query string", "query parameter", .0))]
pub(crate) struct QueryError(pub(crate) DecodeError);

impl ResponseError for QueryError {
    fn status(&self) -> StatusCode {
        StatusCode::BAD_REQUEST
    }

    fn as_response(&self) -> Response {
        refusal_response(self.status(), self)
    }
}

/// What ends an event stream at an event whose payload did not serialize: the
/// body fails there, so the client reads no frame in its place.
#[derive(Debug, thiserror::Error)]
#[error("an event's payload did not serialize; the stream ends")]
pub(crate) struct UnserializedEvent;

/// What [`Form`](crate::Form) refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum FormError {
    /// A body whose `Content-Type` is missing or not a form's: `415`.
    #[error("{}", MediaType("`application/x-www-form-urlencoded`"))]
    MediaType,
    /// The form is not what the type reads: `400`, said by the field and
    /// without its value.
    #[error("{}", Located::of("form", "form field", .0))]
    Malformed(DecodeError),
}

impl ResponseError for FormError {
    fn status(&self) -> StatusCode {
        match self {
            Self::MediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::Malformed(_) => StatusCode::BAD_REQUEST,
        }
    }

    fn as_response(&self) -> Response {
        refusal_response(self.status(), self)
    }
}

/// What [`Multipart`](crate::Multipart) refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum MultipartError {
    /// No `Content-Type`, or one that is not `multipart/form-data`: `415`.
    #[error("{}", MediaType("`multipart/form-data`"))]
    MediaType,
    /// The body does not parse as parts, or a part's text is not UTF-8:
    /// `400`, said by kind. The parser's own sentence is never kept: it names
    /// the field, the header and the bytes the client sent.
    #[error("the multipart body is malformed: {0}")]
    Malformed(std::borrow::Cow<'static, str>),
    /// The next part was asked for with one still held, the handler's mistake:
    /// `500`.
    #[error(
        "a form's next part was asked for while the one before is still held: a form is read in \
         order, one part at a time, so read it or drop it first"
    )]
    PartHeld,
    /// The file the route takes was not sent: `400`.
    #[error("form field `{0}`: missing")]
    Missing(&'static str),
    /// The file came before a text the form owes, or without it: `400`.
    #[error("{text} before the file `{part}`, which is sent last")]
    FileFirst { text: FormError, part: &'static str },
    /// The file is not what its declaration takes: `413` or `415`.
    #[error(transparent)]
    File(Problem),
}

impl ResponseError for MultipartError {
    fn status(&self) -> StatusCode {
        match self {
            Self::MediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::Malformed(_) | Self::Missing(_) | Self::FileFirst { .. } => {
                StatusCode::BAD_REQUEST
            }
            Self::PartHeld => StatusCode::INTERNAL_SERVER_ERROR,
            Self::File(problem) => status_of(problem),
        }
    }

    fn as_response(&self) -> Response {
        match self {
            Self::File(problem) => problem_response(problem),
            _ => refusal_response(self.status(), self),
        }
    }
}

/// A decode failure as an extractor says it: `<whole>: <what>` when it is the
/// payload's as a whole, ``<member> `<path>`: <what>`` when it sits inside.
struct Located<'r> {
    whole: &'static str,
    member: &'static str,
    report: &'r DecodeError,
}

impl<'r> Located<'r> {
    fn of(whole: &'static str, member: &'static str, report: &'r DecodeError) -> Self {
        Self {
            whole,
            member,
            report,
        }
    }
}

impl fmt::Display for Located<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.report.path() {
            Some(path) => write!(f, "{} `{path}`: {}", self.member, self.report),
            None => write!(f, "{}: {}", self.whole, self.report),
        }
    }
}

/// What a body extractor says of a `Content-Type` it does not read: the media
/// type it expected, never the one sent, which the client chose.
struct MediaType(&'static str);

impl fmt::Display for MediaType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the request's content type is not {}", self.0)
    }
}

/// What a path binding can fail on. A value is never carried: a refusal names
/// the parameter and what its type reads.
#[derive(Debug)]
pub(crate) enum PathError {
    /// The parameter is present but its text is not what the field's type
    /// reads: `400`.
    Malformed {
        name: String,
        expected: Cow<'static, str>,
    },
    /// serde recognised the shape and refused the content, before the
    /// parameter was known; [`against`](Self::against) names it.
    Unexpected(Cow<'static, str>),
    /// A type's own refusal, whose message may quote the value: only the fact
    /// is carried.
    Refused,
    /// The handler reads a parameter the route does not declare: a
    /// handler-signature mistake, `500`.
    Undeclared(String),
    /// The route declares a parameter the handler's type refuses to leave
    /// unread: a handler-signature mistake, `500`.
    Unread(String),
    /// The handler reads another number of parameters than the route
    /// declares: a handler-signature mistake, `500`.
    Arity { declared: usize, read: usize },
    /// The handler reads a parameter as a shape one segment cannot hold: a
    /// handler-signature mistake, `500`.
    Unsupported(&'static str),
}

impl PathError {
    pub(crate) fn malformed(name: &str, expected: impl Into<Cow<'static, str>>) -> Self {
        Self::Malformed {
            name: name.to_owned(),
            expected: expected.into(),
        }
    }

    /// Attribute a content refusal to the parameter it was read from: serde's
    /// constructors cannot know it. Idempotent on named variants.
    pub(crate) fn against(self, name: &str) -> Self {
        match self {
            Self::Unexpected(expected) => Self::malformed(name, expected),
            Self::Refused => Self::malformed(name, ACCEPTED),
            named => named,
        }
    }
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed { name, expected } => {
                write!(f, "path parameter `{name}` is not {expected}")
            }
            Self::Unexpected(expected) => write!(f, "path parameter is not {expected}"),
            Self::Refused => write!(f, "path parameter is not {ACCEPTED}"),
            Self::Undeclared(name) => {
                write!(
                    f,
                    "the handler reads `{name}`, a path parameter its route does not declare"
                )
            }
            Self::Unread(name) => {
                write!(
                    f,
                    "the route declares `{name}`, a path parameter the handler does not read"
                )
            }
            Self::Arity { declared, read } => write!(
                f,
                "the handler reads {read} path parameters where its route declares {declared}",
            ),
            Self::Unsupported(shape) => {
                write!(
                    f,
                    "the handler reads a path parameter as {shape}, which one segment cannot hold"
                )
            }
        }
    }
}

impl serde::de::Error for PathError {
    /// The message is dropped unread: it is the type's, and may quote the
    /// parameter it refused.
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self::Refused
    }

    fn missing_field(field: &'static str) -> Self {
        Self::Undeclared(field.to_owned())
    }

    /// serde's default message opens with the value read off the path.
    fn unknown_variant(_variant: &str, expected: &'static [&'static str]) -> Self {
        Self::Unexpected(one_of(expected).into())
    }

    /// A key is a parameter's name, the route's own: a struct refusing it
    /// leaves a declared parameter unread.
    fn unknown_field(field: &str, _expected: &'static [&'static str]) -> Self {
        Self::Unread(field.to_owned())
    }

    /// serde's default quotes the value in full.
    fn invalid_value(
        _unexpected: serde::de::Unexpected<'_>,
        expected: &dyn serde::de::Expected,
    ) -> Self {
        Self::Unexpected(expected.to_string().into())
    }

    /// serde's default quotes the value in full.
    fn invalid_type(
        _unexpected: serde::de::Unexpected<'_>,
        expected: &dyn serde::de::Expected,
    ) -> Self {
        Self::Unexpected(expected.to_string().into())
    }
}

impl std::error::Error for PathError {}

impl ResponseError for PathError {
    fn status(&self) -> StatusCode {
        match self {
            Self::Malformed { .. } | Self::Unexpected(_) | Self::Refused => StatusCode::BAD_REQUEST,
            Self::Undeclared(_) | Self::Unread(_) | Self::Arity { .. } | Self::Unsupported(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        }
    }

    fn as_response(&self) -> Response {
        refusal_response(self.status(), self)
    }
}

/// What an [`OriginRefused`] says, to the client and in its error: never the
/// origin sent.
pub(crate) const ORIGIN_REFUSED: &str =
    "the request's origin is neither this server's own nor one its CORS policy lists";

/// A browser `Origin` the transport's browser-origin check refused (a
/// WebSocket or graphql-ws upgrade, `/mcp`): it answers `403` with a problem
/// document that names no origin, and keeps no value the request carried —
/// the `Origin` sent and the `Host` it was compared to are both the client's
/// — only why, by kind, for the edge's `warn`
/// ([`__origin_refused!`](crate::__origin_refused)).
#[derive(Debug, thiserror::Error)]
#[error("{}", ORIGIN_REFUSED)]
pub struct OriginRefused {
    reason: OriginRefusedReason,
    scheme: Option<OriginScheme>,
    trusted_proxy: bool,
}

impl OriginRefused {
    pub(crate) fn new(
        reason: OriginRefusedReason,
        scheme: Option<OriginScheme>,
        trusted_proxy: bool,
    ) -> Self {
        Self {
            reason,
            scheme,
            trusted_proxy,
        }
    }

    /// The first check the `Origin` failed.
    pub fn reason(&self) -> OriginRefusedReason {
        self.reason
    }

    /// The sent origin's scheme, when the field parsed as a scheme, host and
    /// port.
    pub fn scheme(&self) -> Option<OriginScheme> {
        self.scheme
    }

    /// Whether the request came from a peer `trusted_proxies` lists, whose
    /// forwarded host and scheme the request's own origin was read from.
    pub fn trusted_proxy(&self) -> bool {
        self.trusted_proxy
    }

    /// The settings that would admit the origin, each named with the
    /// deployment's prefix; `None` when no setting admits it, the field being
    /// no origin at all.
    pub fn hint(&self) -> Option<String> {
        let origins = nest_rs_config::var_name("http", "CORS_ORIGINS");
        match self.reason {
            OriginRefusedReason::OriginNotVisibleAscii
            | OriginRefusedReason::OriginNotSerialized
            | OriginRefusedReason::OriginRepeated => None,
            OriginRefusedReason::OriginNull => Some(format!(
                "an opaque origin, a sandboxed or `data:` document's, is admitted only by `*` \
                 in {origins}, which admits every origin"
            )),
            _ if self.trusted_proxy => Some(format!("list the page's origin in {origins}")),
            _ => Some(format!(
                "list the page's origin in {origins}, or the proxy in front of this server \
                 in {}",
                HttpConfig::TRUSTED_PROXIES.var(HttpConfig::NAMESPACE),
            )),
        }
    }
}

/// Why an `Origin` was refused, in RFC 6454's vocabulary: the first check it
/// failed — the field itself, then its comparison with the request's own
/// origin, scheme, host and port in §5's order. Each word is the variant in
/// snake case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OriginRefusedReason {
    /// The field holds a byte outside visible ASCII.
    OriginNotVisibleAscii,
    /// The field is visible ASCII but no origin serialization (§6.2).
    OriginNotSerialized,
    /// The request carries the field more than once (§7.3).
    OriginRepeated,
    /// The field is `null`, an opaque origin, which no listed origin admits.
    OriginNull,
    /// The scheme is not the request's own.
    SchemeDiffers,
    /// The host is not the request's own.
    HostDiffers,
    /// The port is not the request's own.
    PortDiffers,
    /// The request named no host, so it has no origin of its own.
    HostMissing,
}

impl OriginRefusedReason {
    /// The word the line files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OriginNotVisibleAscii => "origin_not_visible_ascii",
            Self::OriginNotSerialized => "origin_not_serialized",
            Self::OriginRepeated => "origin_repeated",
            Self::OriginNull => "origin_null",
            Self::SchemeDiffers => "scheme_differs",
            Self::HostDiffers => "host_differs",
            Self::PortDiffers => "port_differs",
            Self::HostMissing => "host_missing",
        }
    }
}

/// Files `refused` at `warn` on `target`, said by kind: the one line each edge
/// with a browser-origin check files on its own target.
#[doc(hidden)]
#[macro_export]
macro_rules! __origin_refused {
    (target: $target:expr, $refused:expr $(,)?) => {{
        let __refused: &$crate::__private::OriginRefused = $refused;
        $crate::__private::tracing::warn!(
            target: $target,
            reason = __refused.reason().as_str(),
            scheme = __refused
                .scheme()
                .map($crate::__private::OriginScheme::as_str),
            trusted_proxy = __refused.trusted_proxy(),
            hint = __refused.hint().as_deref(),
            "browser origin refused",
        );
    }};
}

impl ResponseError for OriginRefused {
    fn status(&self) -> StatusCode {
        StatusCode::FORBIDDEN
    }

    fn as_response(&self) -> Response {
        problem_response(&Problem::new(403, code::FORBIDDEN).with_detail(ORIGIN_REFUSED))
    }
}

/// What an origin is, as a refusal names the grammar it expects.
pub(crate) const ORIGIN_GRAMMAR: &str = "an origin, `scheme://host[:port]`";

/// Why an entry of an origin list is no origin a browser sends, by kind: the
/// entry is a deployment's data and is never said. Each renders as what the
/// entry is, after the words naming its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NotAnOrigin {
    /// `null`, the opaque origin.
    #[error(
        "is `null`, the opaque origin every sandboxed iframe, `data:` document and redirect \
         across origins sends, whatever site it runs on, so listing it admits every site that \
         asks; drop it, or write `*`, which admits every origin openly and which `credentials` \
         refuses"
    )]
    Null,
    /// A character outside ASCII: an internationalized host not in IDNA's
    /// ASCII form.
    #[error(
        "is not {ORIGIN_GRAMMAR}: it holds a character outside ASCII; write an \
         internationalized host in IDNA's ASCII form (`xn--…`), as browsers send it"
    )]
    NonAscii,
    /// A space or a control character.
    #[error("is not {ORIGIN_GRAMMAR}: it holds a space or a control character")]
    Character,
    /// No `scheme://`.
    #[error("is not {ORIGIN_GRAMMAR}: it names no scheme")]
    NoScheme,
    /// A scheme that is none (RFC 3986 §3.1).
    #[error("is not {ORIGIN_GRAMMAR}: its scheme is none (RFC 3986 §3.1)")]
    Scheme,
    /// Userinfo before the host.
    #[error("is not {ORIGIN_GRAMMAR}: it carries userinfo, which no origin holds")]
    Userinfo,
    /// A path, a trailing `/` included.
    #[error(
        "is not {ORIGIN_GRAMMAR}: it carries a path, a trailing `/` included, where an origin \
         ends at its host or port"
    )]
    Path,
    /// A query.
    #[error("is not {ORIGIN_GRAMMAR}: it carries a query")]
    Query,
    /// A fragment.
    #[error("is not {ORIGIN_GRAMMAR}: it carries a fragment")]
    Fragment,
    /// An empty host.
    #[error("is not {ORIGIN_GRAMMAR}: it names no host")]
    NoHost,
    /// A host that is no domain name nor IP address, one that ends in a
    /// number (`app.123`) but is no IPv4 address included.
    #[error("is not {ORIGIN_GRAMMAR}: its host is neither a domain name nor an IP address")]
    Host,
    /// A port that is no number from 0 to 65535.
    #[error("is not {ORIGIN_GRAMMAR}: its port is no number from 0 to 65535")]
    Port,
}

/// Why a value is no [`TrustedProxy`](crate::TrustedProxy), by kind: it is a
/// deployment's data and is never said.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TrustedProxyError {
    /// Neither an IP address nor one and a prefix length.
    Grammar,
    /// A prefix length past the bits its address holds.
    PrefixLength,
    /// `/0`, whose list would believe every caller's forwarding headers.
    EveryAddress,
    /// An address with bits set past its prefix: a single proxy's address or
    /// the range's first one, which of the two is not for the list to guess.
    BitsPastPrefix,
}

impl TrustedProxyError {
    /// What the value is, to read after the words naming it: `entry 2 of the
    /// list`, at a boot's refusal.
    pub(crate) const fn predicate(self) -> &'static str {
        self.sentence().split_at(REFUSED_ENTRY.len()).1
    }

    /// The refusal read on its own, what `Display` writes: the entry, then the
    /// [`predicate`](Self::predicate).
    pub(crate) const fn sentence(self) -> &'static str {
        self.literal_refusal().split_at(LITERAL_SITE.len()).1
    }

    /// What a build refusing a [`trusted_proxy!`](macro@crate::trusted_proxy)
    /// literal says: the [`sentence`](Self::sentence), the macro in front. The
    /// one place each refusal is worded, since a constant's panic formats a
    /// `&str` and nothing else.
    pub(crate) const fn literal_refusal(self) -> &'static str {
        match self {
            Self::Grammar => {
                "`trusted_proxy!`: this trusted proxy entry is neither an IP address nor a CIDR \
                 range (`10.0.0.0/8`)"
            }
            Self::PrefixLength => {
                "`trusted_proxy!`: this trusted proxy entry is a CIDR range whose prefix length \
                 is past the bits its address holds"
            }
            Self::EveryAddress => {
                "`trusted_proxy!`: this trusted proxy entry is a `/0` range, under which every \
                 caller could forge the address it is attributed to; name your proxies' own range"
            }
            Self::BitsPastPrefix => {
                "`trusted_proxy!`: this trusted proxy entry is a CIDR range with address bits set \
                 past its prefix; write the range's first address, or the proxy's address alone"
            }
        }
    }
}

/// The site every [`TrustedProxyError::literal_refusal`] opens with.
const LITERAL_SITE: &str = "`trusted_proxy!`: ";

/// The words every [`TrustedProxyError::sentence`] opens with.
const REFUSED_ENTRY: &str = "this trusted proxy entry ";

impl fmt::Display for TrustedProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.sentence())
    }
}

/// Why a WebSocket opening handshake was refused (RFC 6455 §4.2.1): each
/// answers a problem document that names what the handshake lacks, never a
/// value the request sent.
#[cfg(feature = "websocket")]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum HandshakeRefused {
    /// Not a `GET` — a `HEAD` the route table answers through its `GET` entry
    /// included: `400`. The `405` naming what an address serves is the route
    /// table's, which knows it.
    #[error("a WebSocket handshake is a GET request")]
    MethodNotGet,
    /// `Upgrade` lists no `websocket`: `400`.
    #[error("a WebSocket handshake carries `Upgrade: websocket`")]
    UpgradeNotWebSocket,
    /// `Connection` lists no `upgrade`: `400`.
    #[error("a WebSocket handshake carries `Connection: Upgrade`")]
    ConnectionNotUpgrade,
    /// `Sec-WebSocket-Key` is absent, repeated, or not 16 bytes in base64:
    /// `400`.
    #[error("a WebSocket handshake carries one `Sec-WebSocket-Key` of 16 bytes in base64")]
    KeyMalformed,
    /// `Sec-WebSocket-Version` is absent, repeated, or not `13`: `426` with
    /// `Sec-WebSocket-Version: 13` (§4.4).
    #[error("this server speaks WebSocket version 13")]
    VersionUnsupported,
    /// The connection under the request cannot switch protocols — HTTP/1.0,
    /// or no connection at all, as in process: `426`.
    #[error("this connection cannot switch protocols; a WebSocket opens over HTTP/1.1")]
    NotUpgradable,
    /// `Sec-WebSocket-Protocol` offers none of the subprotocols the endpoint
    /// speaks, listed here: `400`.
    #[error("a WebSocket handshake here offers one of the subprotocols {}", .0.join(", "))]
    SubprotocolNotOffered(&'static [&'static str]),
}

#[cfg(feature = "websocket")]
impl ResponseError for HandshakeRefused {
    fn status(&self) -> StatusCode {
        match self {
            Self::VersionUnsupported | Self::NotUpgradable => StatusCode::UPGRADE_REQUIRED,
            Self::MethodNotGet
            | Self::UpgradeNotWebSocket
            | Self::ConnectionNotUpgrade
            | Self::KeyMalformed
            | Self::SubprotocolNotOffered(_) => StatusCode::BAD_REQUEST,
        }
    }

    fn as_response(&self) -> Response {
        use http::HeaderValue;
        use http::header::{CONNECTION, SEC_WEBSOCKET_VERSION, UPGRADE};

        let mut response = ProblemDetails::from_status(self.status())
            .with_detail(self.to_string())
            .into_response();
        let headers = response.headers_mut();
        match self {
            // RFC 9110 §15.5.22: a `426` names the protocol to switch to.
            Self::VersionUnsupported | Self::NotUpgradable => {
                headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
                headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
                if *self == Self::VersionUnsupported {
                    headers.insert(SEC_WEBSOCKET_VERSION, HeaderValue::from_static("13"));
                }
            }
            Self::MethodNotGet
            | Self::UpgradeNotWebSocket
            | Self::ConnectionNotUpgrade
            | Self::KeyMalformed
            | Self::SubprotocolNotOffered(_) => {}
        }
        response
    }
}

/// What a header a type refused in its own words is said not to be.
const ACCEPTED: &str = "a value its type accepts";

/// What a header binding can fail on. Each variant names the header; none
/// carries its value.
#[derive(Debug)]
pub(crate) enum HeaderError {
    /// A field without a default (i.e. not `Option<_>`) whose header is absent.
    Missing(String),
    /// The header is present but its value is not what the field's type needs.
    Malformed {
        name: String,
        expected: Cow<'static, str>,
    },
    /// serde recognised the shape and refused the content. It carries what was
    /// *expected*, never what was read; [`against`](Self::against) names the header.
    Unexpected(Cow<'static, str>),
    /// A type's own refusal (`deserialize_with`, a `Deserialize` impl calling
    /// `custom`); its message may quote the value, so only the fact is carried.
    Refused,
    /// A field naming something that cannot be a header name — the developer's
    /// mistake, surfaced on a request.
    NotAHeaderName(String),
}

impl HeaderError {
    pub(crate) fn not_a_header_name(field: &str) -> Self {
        Self::NotAHeaderName(field.to_owned())
    }

    pub(crate) fn malformed(name: &str, expected: impl Into<Cow<'static, str>>) -> Self {
        Self::Malformed {
            name: name.to_owned(),
            expected: expected.into(),
        }
    }

    /// Attribute a content refusal to the header it was read from: serde's
    /// constructors are static and cannot know it. Idempotent on named variants.
    pub(crate) fn against(self, name: &str) -> Self {
        match self {
            Self::Unexpected(expected) => Self::malformed(name, expected),
            Self::Refused => Self::malformed(name, ACCEPTED),
            named => named,
        }
    }
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(name) => write!(f, "missing required header `{name}`"),
            Self::Malformed { name, expected } => {
                write!(f, "header `{name}` is not {expected}")
            }
            Self::Unexpected(expected) => write!(f, "header value is not {expected}"),
            Self::Refused => write!(f, "header value is not {ACCEPTED}"),
            Self::NotAHeaderName(field) => write!(
                f,
                "`{field}` is not a valid header name, so no request can carry it — fix the \
                 field's `#[serde(rename = \"…\")]`",
            ),
        }
    }
}

impl serde::de::Error for HeaderError {
    /// The message is dropped unread: it is the type's, and may quote the
    /// header it refused.
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self::Refused
    }

    fn missing_field(field: &'static str) -> Self {
        Self::Missing(field.to_owned())
    }

    /// serde's default message opens with the value read off the wire, which
    /// must not be echoed.
    fn unknown_variant(_variant: &str, expected: &'static [&'static str]) -> Self {
        Self::Unexpected(one_of(expected).into())
    }

    /// One rule over every value-interpolating constructor.
    fn unknown_field(_field: &str, expected: &'static [&'static str]) -> Self {
        Self::Unexpected(one_of(expected).into())
    }

    /// serde's default quotes the value in full.
    fn invalid_value(
        _unexpected: serde::de::Unexpected<'_>,
        expected: &dyn serde::de::Expected,
    ) -> Self {
        Self::Unexpected(expected.to_string().into())
    }

    /// serde's default quotes the value in full.
    fn invalid_type(
        _unexpected: serde::de::Unexpected<'_>,
        expected: &dyn serde::de::Expected,
    ) -> Self {
        Self::Unexpected(expected.to_string().into())
    }
}

impl std::error::Error for HeaderError {}

nest_rs_core::inventory::submit! { nest_rs_core::SafeLink::of(&say_h2) }

/// A GOAWAY error of h2's, said as h2 says it without the debug data its
/// `Display` appends — the peer's own bytes; every other h2 error says nothing
/// it was sent, and is left as it reads.
fn say_h2(error: &h2::Error) -> Option<String> {
    if !error.is_go_away() {
        return None;
    }
    let initiator = if error.is_remote() {
        "received"
    } else if error.is_library() {
        "detected"
    } else {
        "sent by user"
    };
    let reason = error
        .reason()
        .map_or_else(|| "no reason".to_owned(), |reason| reason.to_string());
    Some(format!("connection error {initiator}: {reason}"))
}

#[cfg(test)]
mod tests {
    use http::{HeaderValue, header};

    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    struct Marker(&'static str);

    #[derive(Debug, Clone, PartialEq)]
    struct Untouched;

    #[derive(Debug, thiserror::Error, PartialEq)]
    #[error("order {0} is already paid")]
    struct AlreadyPaid(u32);

    async fn problem_of(response: Response) -> serde_json::Value {
        let bytes = response.into_body().into_bytes().await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// What h2 ends a connection on when its peer says GOAWAY, quoting
    /// `debug_data`.
    async fn goaway(debug_data: &[u8]) -> h2::Error {
        use tokio::io::AsyncWriteExt as _;

        let (mut peer, io) = tokio::io::duplex(1024);
        let mut frames = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
        // An empty SETTINGS frame, then a GOAWAY: no stream, PROTOCOL_ERROR.
        frames.extend_from_slice(&[0, 0, 0, 0x4, 0, 0, 0, 0, 0]);
        let length = u8::try_from(8 + debug_data.len()).expect("one byte of length");
        frames.extend_from_slice(&[0, 0, length, 0x7, 0, 0, 0, 0, 0]);
        frames.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0x1]);
        frames.extend_from_slice(debug_data);
        peer.write_all(&frames).await.expect("the frames are sent");

        let mut connection = h2::server::handshake(io)
            .await
            .expect("the preface is read");
        let Some(Err(error)) = connection.accept().await else {
            panic!("the connection ends on the GOAWAY");
        };
        error
    }

    /// `std` makes a pointer to an error an error displaying the one it
    /// holds: an error naming h2's as its source behind one hands out the
    /// pointer, said as the error it holds.
    #[tokio::test]
    async fn a_goaway_named_as_a_source_behind_a_pointer_is_said_without_its_debug_data() {
        #[derive(Debug, thiserror::Error)]
        #[error("the call failed")]
        struct Naming<S: Error + 'static>(#[source] S);

        let quoting = goaway(b"sk_live_quoted").await;
        assert!(quoting.to_string().contains("sk_live"), "{quoting}");
        let erased: std::sync::Arc<dyn Error + Send + Sync> =
            std::sync::Arc::new(goaway(b"sk_live_quoted").await);
        for said in [
            nest_rs_core::error_message(&Naming(quoting)),
            nest_rs_core::error_message(&Naming(std::sync::Arc::new(
                goaway(b"sk_live_quoted").await,
            ))),
            nest_rs_core::error_message(&Naming(Box::new(goaway(b"sk_live_quoted").await))),
            nest_rs_core::error_message(&Naming(erased)),
        ] {
            assert_eq!(
                said,
                "the call failed: connection error received: unspecific protocol error detected"
            );
        }
    }

    /// A handshake refused for the protocol its connection speaks answers
    /// the `426` class, one refused for its head the `400` one.
    #[cfg(feature = "websocket")]
    #[tokio::test]
    async fn a_refused_handshake_names_the_class_of_its_status() {
        for (refused, class) in [
            (HandshakeRefused::VersionUnsupported, "UPGRADE_REQUIRED"),
            (HandshakeRefused::NotUpgradable, "UPGRADE_REQUIRED"),
            (HandshakeRefused::KeyMalformed, "INVALID_ARGUMENT"),
        ] {
            let problem = problem_of(refused.as_response()).await;
            assert_eq!(problem["code"], class, "{refused:?}: {problem}");
        }
    }

    #[tokio::test]
    async fn extensions_on_an_error_overwrite_the_response_extension_when_rendered() {
        let ready = Response::builder()
            .status(StatusCode::CONFLICT)
            .extension(Marker("response"))
            .extension(Untouched)
            .finish();
        let mut error = HttpError::from_response(ready);
        error.extensions_mut().insert(Marker("error"));

        let rendered = error.into_response();

        assert_eq!(
            rendered.extensions().get::<Marker>(),
            Some(&Marker("error"))
        );
        assert_eq!(
            rendered.extensions().get::<Untouched>(),
            Some(&Untouched),
            "a value of another type stays",
        );
    }

    /// The status an error is read by before it renders is the one it answers,
    /// a body's failure held behind a pointer included.
    #[test]
    fn an_error_saying_no_problem_has_the_status_it_answers() {
        #[derive(Debug, thiserror::Error)]
        #[error("the upload failed")]
        struct Silent(#[source] std::sync::Arc<std::io::Error>);

        impl ToProblem for Silent {
            fn to_problem(&self) -> Option<Problem> {
                None
            }
        }

        let refused = BodyError::TooLarge { limit: 64 };
        for (failed, status) in [
            (
                std::io::Error::other(refused),
                StatusCode::PAYLOAD_TOO_LARGE,
            ),
            (
                std::io::Error::other("db-primary refused"),
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
        ] {
            let error = HttpError::from(Silent(std::sync::Arc::new(failed)));
            assert_eq!(error.status(), status);
            assert_eq!(error.rendered_ref().status(), status);
        }
    }

    #[test]
    fn downcast_round_trips_the_source() {
        let error = HttpError::new(AlreadyPaid(7), StatusCode::CONFLICT);
        assert_eq!(error.downcast_ref::<AlreadyPaid>(), Some(&AlreadyPaid(7)));

        let error = error.downcast::<std::fmt::Error>().unwrap_err();
        assert_eq!(
            error.status(),
            StatusCode::CONFLICT,
            "a miss hands the error back"
        );
        assert_eq!(error.downcast::<AlreadyPaid>().ok(), Some(AlreadyPaid(7)));

        let typed = HttpError::from(BodyError::NotUtf8);
        assert!(typed.is::<BodyError>());
        assert!(matches!(
            typed.downcast::<BodyError>(),
            Ok(BodyError::NotUtf8)
        ));

        assert!(!HttpError::from_status(StatusCode::NOT_FOUND).is::<AlreadyPaid>());
    }

    #[tokio::test]
    async fn an_error_renders_a_problem_document_without_a_round_trip() {
        let decode = serde_json::from_str::<u32>("\"hunter2\"").unwrap_err();
        let rendered = HttpError::new(decode, StatusCode::BAD_REQUEST).into_response();
        assert_eq!(rendered.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            rendered.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let problem = problem_of(rendered).await;
        assert_eq!(problem["status"], 400);
        assert!(
            problem.get("detail").is_none(),
            "a cause is the operator's, a 4xx's included: {problem}"
        );

        let failure = std::io::Error::other("connection to db-primary refused");
        let rendered = HttpError::new(failure, StatusCode::BAD_GATEWAY).into_response();
        assert_eq!(rendered.status(), StatusCode::BAD_GATEWAY);
        let problem = problem_of(rendered).await;
        assert_eq!(problem["status"], 502);
        assert!(
            problem.get("detail").is_none(),
            "a 5xx answers without a detail"
        );

        let rendered = HttpError::from_status(StatusCode::UNAUTHORIZED).into_response();
        assert_eq!(rendered.headers()[header::WWW_AUTHENTICATE], "Bearer");
        assert_eq!(
            rendered.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
    }

    #[tokio::test]
    async fn a_response_error_renders_its_own_answer() {
        let refused = HttpError::from(BodyError::TooLarge { limit: 64 }).into_response();
        assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(
            problem_of(refused).await["detail"],
            "the body is larger than 64 bytes"
        );

        let custom = crate::ProblemDetails::conflict().with_type("urn:problem:paid");
        let rendered = HttpError::from(custom).into_response();
        assert_eq!(rendered.status(), StatusCode::CONFLICT);
        assert_eq!(problem_of(rendered).await["type"], "urn:problem:paid");

        let teapot = Response::builder()
            .status(StatusCode::IM_A_TEAPOT)
            .header(header::RETRY_AFTER, HeaderValue::from_static("5"))
            .finish();
        let rendered = HttpError::from_response(teapot).into_response();
        assert_eq!(rendered.status(), StatusCode::IM_A_TEAPOT);
        assert_eq!(rendered.headers()[header::RETRY_AFTER], "5");
    }

    #[test]
    fn an_http_error_is_a_std_error_with_its_cause_as_source() {
        let error: Box<dyn Error + Send + Sync> =
            Box::new(HttpError::new(AlreadyPaid(3), StatusCode::CONFLICT));

        assert_eq!(error.to_string(), "order 3 is already paid");
        let source = error.source().expect("the cause is the source");
        assert_eq!(source.downcast_ref::<AlreadyPaid>(), Some(&AlreadyPaid(3)));
        assert_eq!(
            nest_rs_core::error_message(&*error),
            "order 3 is already paid",
            "the chain says the cause once",
        );
        assert!(HttpError::from_status(StatusCode::GONE).source().is_none());
    }

    #[tokio::test]
    async fn a_failed_route_answers_an_opaque_500_and_keeps_its_chain_for_the_log() {
        let failure = anyhow::anyhow!("pool exhausted on db-primary").context("loading order 42");
        let error = HttpError::failed(nest_rs_core::boxed_error(failure));

        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let logged = nest_rs_core::error_message(&error);
        assert!(logged.contains("loading order 42"), "{logged}");
        assert!(logged.contains("pool exhausted on db-primary"), "{logged}");

        let rendered = error.into_response();
        assert_eq!(rendered.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let bytes = rendered.into_body().into_bytes().await.unwrap();
        let body = std::str::from_utf8(&bytes).unwrap();
        assert!(
            !body.contains("db-primary"),
            "nothing of the chain reaches the wire: {body}"
        );
        assert!(!body.contains("order 42"), "{body}");
    }

    #[tokio::test]
    async fn a_problem_details_answered_opaquely_is_withheld_and_one_rendering_itself_is_not() {
        let refused = || ProblemDetails::internal().with_detail("db-primary refused");
        let status = StatusCode::INTERNAL_SERVER_ERROR;

        for opaque in [
            HttpError::failed(nest_rs_core::boxed_error(anyhow::Error::from(refused()))),
            HttpError::new(refused(), status),
        ] {
            let body = problem_of(opaque.rendered_ref()).await;
            assert_eq!(body.get("detail"), None, "{body}");
            assert_eq!(
                opaque.withheld_behind(status),
                Some(Withheld::Failed(
                    "500: Internal Server Error — db-primary refused".to_owned()
                )),
                "what the answer withheld is filed",
            );
        }

        let typed = HttpError::from(refused());
        let body = problem_of(typed.rendered_ref()).await;
        assert_eq!(body["detail"], "db-primary refused", "{body}");
        assert_eq!(
            typed.withheld_behind(status),
            None,
            "it answered all it held"
        );
    }

    /// What a handler wraps a denial it did not raise in.
    #[derive(Debug, thiserror::Error)]
    #[error("the partner did not answer")]
    struct PartnerError(#[source] Denial);

    /// The status a handler states is its answer, whatever the cause beneath it says.
    #[tokio::test]
    async fn a_denial_is_answered_only_where_no_status_was_stated() {
        let hidden = || Denial::forbidden("post 42 belongs to tenant acme");
        let refused = || PartnerError(Denial::unauthorized("the partner refused our token"));
        for (stated, status, filed) in [
            (HttpError::new(hidden(), StatusCode::NOT_FOUND), 404, None),
            (
                HttpError::new(refused(), StatusCode::BAD_GATEWAY),
                502,
                Some(Withheld::Failed(
                    "the partner did not answer: the partner refused our token".to_owned(),
                )),
            ),
        ] {
            let response = stated.rendered_ref();
            assert_eq!(response.status(), status);
            assert_eq!(stated.withheld_behind(response.status()), filed);
            let body = problem_of(response).await;
            assert_eq!(body.get("detail"), None, "{body}");
        }

        let busy = Denial::unavailable(Some(7), "the ledger did not answer");
        for (denial, status, wait) in [(hidden(), 403, None), (busy, 503, Some("7"))] {
            let response = HttpError::failed(Box::new(denial)).rendered_ref();
            assert_eq!(response.status(), status);
            let retry = response.headers().get(header::RETRY_AFTER);
            assert_eq!(retry.map(|wait| wait.to_str().unwrap()), wait);
        }
    }
}
