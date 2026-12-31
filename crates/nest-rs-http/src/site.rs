//! One unit of the HTTP edge — a routed request, a self-mount's request, what
//! the router answers itself — run through the pipeline: its site's chains,
//! composed once at mount, dispatched inside the unit of work the request
//! runs, with the request's deadline handed to that unit, and its answer
//! rendered by the edge's one rule.

use std::future::Future;
use std::sync::Arc;

use http::{StatusCode, Uri, Version};
use nest_rs_core::__private::{
    RefusedAnswer, Shape, Tail, UnitChains, Withheld, caught_problem, dispatch, is_refusal,
    new_unit_context,
};
use nest_rs_core::{
    Failure, Handler, Outcome, Problem, ServedAddress, Settled, UnitContext, UnitView as _,
};
use nest_rs_database::{
    ExecutorScope, TransactionPolicy, UnhonouredError, UnitOfWork, UnitSpec, run_unit,
};
use nest_rs_guards::Denial;

use crate::client_ip::ClientOrigin;
use crate::deadline::RequestDeadline;
use crate::endpoint::{BoxEndpoint, Endpoint};
use crate::error::{HttpError, Result, body_refusal, file};
use crate::guard_stage::denial_response;
use crate::location::caller_uri;
use crate::problem::{ProblemDetails, problem_response};
use crate::request::Request;
use crate::response::{IntoResponse, Response};
use crate::view::HttpView;

/// What a site runs last: the handler, a mount's endpoint, the router's own
/// answer.
pub(crate) trait SiteTail: Send + Sync + 'static {
    /// Answer `req`, which the unit's view holds: what the tail leaves of it —
    /// its head at least — the layers read once it answered.
    fn answer(&self, req: &mut Request) -> impl Future<Output = Result<Response>> + Send;
}

/// An endpoint that takes its request whole as a site's tail: a self-mount's
/// entry, the router's fallback, a route a controller registers by hand.
pub(crate) struct EndpointTail {
    endpoint: BoxEndpoint,
    /// Whether a layer can read the request once the endpoint took it: the
    /// view then keeps a copy of its head.
    keeps_head: bool,
}

impl EndpointTail {
    /// `endpoint` as the tail of a site running `chains`.
    pub(crate) fn new(endpoint: BoxEndpoint, chains: &UnitChains) -> Self {
        Self {
            endpoint,
            keeps_head: chains.shape() == Shape::Layered,
        }
    }
}

impl SiteTail for EndpointTail {
    async fn answer(&self, req: &mut Request) -> Result<Response> {
        let left = match self.keeps_head {
            true => req.head_copy(),
            false => Request::builder().finish(),
        };
        let taken = std::mem::replace(req, left);
        // The endpoint takes the request whole, and what is left of it may
        // hold no head: the address its answer is stamped on is kept first.
        let caller = caller_uri(&taken).clone();
        let mut response = self.endpoint.call(taken).await?;
        stamp_answer(|| &caller, &mut response);
        Ok(response)
    }
}

/// Write the headers a typed answer carries until the URI the caller
/// addressed is at hand — a `Created`'s `Location`, a
/// `Paginated`'s `Link` — whoever answered it: every tail
/// running a developer's code calls it on its answer. `caller` is read only
/// for an answer carrying one.
pub(crate) fn stamp_answer<'a>(caller: impl Fn() -> &'a Uri, response: &mut Response) {
    crate::created::stamp_location(|| caller().path(), response);
    crate::paginated::stamp_next_link(caller, response);
}

/// A refusal [`replace_refused`] answers in place of a reply: what it holds since is of the
/// layers around it.
#[derive(Clone, Copy)]
struct Replaced;

/// Answer the refusal a reply's wire row met as it serialized (`Json`) in place of the whole
/// reply, whose headers may name the row or have it cached, still to be filed
/// ([`take_refusal`]). Every stage a reply is handed over at runs it, and the first does it: the
/// layers around write their headers over the refusal.
pub(crate) fn replace_refused(response: &mut Response) {
    let extensions = response.extensions();
    let Some(refused) = extensions.get::<RefusedAnswer>().copied() else {
        return;
    };
    if extensions.get::<Replaced>().is_none() {
        *response = problem_response(&refused.refusal().problem());
        response.extensions_mut().insert(refused);
        response.extensions_mut().insert(Replaced);
    }
}

/// The refusal `response` answers in place of a reply ([`replace_refused`]), taken once, to be
/// filed. It goes out under the refusal's own status, by which its unit rolls back, whatever a
/// layer around wrote over it.
pub(crate) fn take_refusal(response: &mut Response) -> Option<RefusedAnswer> {
    replace_refused(response);
    let extensions = response.extensions_mut();
    let refused = extensions.remove::<RefusedAnswer>()?;
    extensions.remove::<Replaced>();
    let status = problem_response(&refused.refusal().problem()).status();
    response.set_status(status);
    Some(refused)
}

/// Answer the refusal of a reply whose wire row refused ([`take_refusal`]), and say whether it
/// did. Its line is filed at the unit `handler` dispatches, served at `served`, by the first
/// stage holding the answer that names the unit.
fn refuse_reply(handler: &Handler, served: ServedAddress<'_>, response: &mut Response) -> bool {
    let Some(refused) = take_refusal(response) else {
        return false;
    };
    refused.file_at(Some(handler), served);
    true
}

/// How the unit of work a request runs is settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnitPolicy {
    /// One transaction for a method that changes state, the pool for a safe
    /// one, its body cut at the request's deadline.
    ByMethod,
    /// The pool whatever the method, its cut left to the edge: the units the
    /// request carries — GraphQL's, MCP's operations — settle their own work.
    Carried,
}

/// One HTTP site, mounted: what its unit runs through, and its tail.
pub(crate) struct SiteEndpoint<T> {
    handler: &'static Handler,
    chains: Arc<UnitChains>,
    /// The binding the unit opens through, with its policy; `None` when no
    /// binding is imported or the site runs no unit of work.
    unit: Option<(Arc<dyn UnitOfWork>, UnitPolicy)>,
    tail: T,
}

impl<T: SiteTail> SiteEndpoint<T> {
    /// The site `handler` declares, running `chains` around `tail`, inside a
    /// unit of `unit`'s binding when one is given.
    pub(crate) fn new(
        handler: &'static Handler,
        chains: Arc<UnitChains>,
        unit: Option<(Arc<dyn UnitOfWork>, UnitPolicy)>,
        tail: T,
    ) -> Self {
        Self {
            handler,
            chains,
            unit,
            tail,
        }
    }
}

/// What one unit answered, and whether its unit of work commits: an error a
/// site running no layer met is rendered inside its unit and goes on to the
/// edge, which files what it withholds naming the route, its request emptied
/// by an endpoint that took it whole.
struct Answered {
    response: Result<Response>,
    commits: bool,
}

/// A unit commits on a success: a handler error, a refusal or a `4xx`/`5xx`
/// it answered — however a layer answered it — rolls it back, as does an
/// interim status, which the site answers `500` for ([`refuse_interim`]).
fn commits(answered: &Answered) -> bool {
    answered.commits
}

/// What a unit whose binding could not honour it answers: the opaque `500`,
/// the driver having said why.
fn unhonoured(_: UnhonouredError) -> Answered {
    Answered {
        response: Ok(ProblemDetails::internal().into_response()),
        commits: false,
    }
}

impl<T: SiteTail> Endpoint for SiteEndpoint<T> {
    async fn call(&self, mut req: Request) -> Result<Response> {
        req.set_handler(self.handler);
        match &self.unit {
            // Nothing bound and no unit of work: the tail alone, as it answers.
            None if self.chains.shape() == Shape::Bare => {
                let mut response = self.tail.answer(&mut req).await?;
                let served = ServedAddress::route(req.verb(), req.route());
                refuse_reply(self.handler, served, &mut response);
                Ok(response)
            }
            None => self.dispatched(req).await.response,
            Some((unit, policy)) => self.in_unit(unit, *policy, req).await,
        }
    }
}

impl<T: SiteTail> SiteEndpoint<T> {
    /// The unit inside a unit of work of `unit`'s binding, cut at the
    /// request's deadline when `policy` cuts it there.
    async fn in_unit(
        &self,
        unit: &Arc<dyn UnitOfWork>,
        policy: UnitPolicy,
        req: Request,
    ) -> Result<Response> {
        let (transaction, cuts) = match policy {
            UnitPolicy::ByMethod if req.method().is_safe() => (TransactionPolicy::Pool, true),
            UnitPolicy::ByMethod => (TransactionPolicy::PerUnit, true),
            UnitPolicy::Carried => (TransactionPolicy::Pool, false),
        };
        let spec = UnitSpec::new(crate::unit::REQUEST, ExecutorScope::Request, transaction);
        let deadline = req
            .extensions()
            .get::<RequestDeadline>()
            .filter(|_| cuts)
            .cloned();
        let Some(deadline) = deadline else {
            return run_unit(Some(unit), spec, self.dispatched(req), commits, unhonoured)
                .await
                .response;
        };
        // The unit cuts its body at the deadline, and the edge then waits its
        // settle: a commit is never cut.
        deadline.hand_to_unit(unit.settle_net());
        let at = deadline.at();
        let cut = async move {
            match tokio::time::timeout_at(at, self.dispatched(req)).await {
                Ok(answered) => answered,
                Err(_) => Answered {
                    response: Ok(deadline.timed_out()),
                    commits: false,
                },
            }
        };
        run_unit(Some(unit), spec.with_deadline(at), cut, commits, unhonoured)
            .await
            .response
    }

    /// The unit through its chains, answered.
    async fn dispatched(&self, mut req: Request) -> Answered {
        let version = req.version();
        if self.chains.shape() == Shape::Bare {
            return match self.tail.answer(&mut req).await {
                Ok(mut response) => {
                    let served = ServedAddress::route(req.verb(), req.route());
                    refuse_reply(self.handler, served, &mut response);
                    refuse_interim(&mut response, version);
                    Answered {
                        commits: !is_error(&response),
                        response: Ok(response),
                    }
                }
                Err(error) => Answered {
                    response: Err(error.prerendered(version)),
                    commits: false,
                },
            };
        }
        let peer = req
            .extensions()
            .get::<ClientOrigin>()
            .map(|origin| origin.peer());
        let deadline = req
            .extensions()
            .get::<RequestDeadline>()
            .map(RequestDeadline::at);
        let mut view = HttpView::new(req);
        let outcome = {
            let mut cx = new_unit_context(self.handler, &mut view, peer, deadline);
            dispatch(&mut cx, &self.chains, &mut Running(&self.tail)).await
        };
        let commits = outcome.is_ok();
        let mut response = render(self.handler, &mut view, outcome, version);
        // What a layer answered around the tail: an exception filter's own reply.
        let served = view.served_address().unwrap_or_default();
        let refused = refuse_reply(self.handler, served, &mut response);
        // What a layer answered over the unit, refused once every layer returned.
        let refused = refuse_interim(&mut response, version) || refused;
        Answered {
            response: Ok(response),
            commits: commits && !refused,
        }
    }
}

/// Whether `response` answers an error: a `4xx` or a `5xx`.
pub(crate) fn is_error(response: &Response) -> bool {
    let status = response.status();
    status.is_client_error() || status.is_server_error()
}

/// Whether `status`, answered to a request of `version`, is interim (RFC 9110
/// §15.2), no final answer: any `1xx` but the `101` of an HTTP/1.1 upgrade,
/// the one hyper switches on. HTTP/1.0 defines no `1xx`, and HTTP/2 removed
/// the `101` (RFC 9113 §8.6).
fn is_interim(status: StatusCode, version: Version) -> bool {
    status.is_informational()
        && !(status == StatusCode::SWITCHING_PROTOCOLS && version == Version::HTTP_11)
}

/// Answer the opaque `500` in place of `response` when its status is interim
/// for a request of `version`, and say whether it did: hyper writes a bare
/// `500` over such a head on HTTP/1 and sends it as written on HTTP/2, where
/// no final response follows. Said once at `error`, by the first stage holding
/// the answer: the `500` it leaves is final.
pub(crate) fn refuse_interim(response: &mut Response, version: Version) -> bool {
    let status = response.status();
    if !is_interim(status, version) {
        return false;
    }
    tracing::error!(
        target: crate::target::HTTP,
        status = status.as_u16(),
        "a response carried an interim status; answered 500",
    );
    *response = ProblemDetails::internal().into_response();
    true
}

/// A site's tail as the pipeline runs it: the request the view holds handed
/// to it, the answer written back into the view. A handler's error, a
/// `4xx`/`5xx` it answered or an interim status, answered `500` in its place
/// ([`refuse_interim`]), fails the unit, answered: the exception filters
/// see it, and a failed unit never commits. A reply's row that refused files its
/// line here, before a filter can answer over it; what the client is not told is
/// filed once the unit's answer is final ([`render`]).
struct Running<'t, T>(&'t T);

impl<T: SiteTail> Tail for Running<'_, T> {
    fn call(&mut self, cx: &mut UnitContext<'_>) -> impl Future<Output = Outcome> + Send {
        let tail = self.0;
        async move {
            let handler = cx.handler();
            let view = HttpView::of(cx)?;
            let version = view.request().version();
            let answered = tail.answer(view.request_mut()).await;
            match answered {
                Ok(mut response) => {
                    let served = view.served_address().unwrap_or_default();
                    refuse_reply(handler, served, &mut response);
                    refuse_interim(&mut response, version);
                    let status = response.status();
                    let failed = is_error(&response);
                    let settled = view.respond(response);
                    match failed {
                        false => Ok(settled),
                        true => {
                            Err(Failure::from(HttpError::from_status(status)).answered(settled))
                        }
                    }
                }
                Err(error) => {
                    let (mut response, error) = error.rendered_kept();
                    refuse_interim(&mut response, version);
                    let settled = view.respond(response);
                    Err(Failure::from(error).answered(settled))
                }
            }
        }
    }

    fn answer_failure(&mut self, cx: &mut UnitContext<'_>, failure: &Failure) -> Option<Settled> {
        let view = HttpView::of(cx).ok()?;
        let mut response = failure_response(failure);
        refuse_interim(&mut response, view.request().version());
        Some(view.respond(response))
    }
}

/// The response `outcome` answers at `handler`'s site: the reply the view
/// holds, an exception filter's problem over it, or, for a failure nobody
/// answered, the edge's one rule. A failure's chain the answer keeps from the
/// client is filed here, once, by the status it went out with, an interim
/// status a layer answered it with refused first, naming the route the view's
/// request addresses.
fn render(handler: &Handler, view: &mut HttpView, outcome: Outcome, version: Version) -> Response {
    let failure = match outcome {
        Ok(_) => {
            return view.take_response().unwrap_or_else(|| {
                tracing::error!(
                    target: crate::target::HTTP,
                    site = handler.address(),
                    "a unit settled without a response; answered 500",
                );
                ProblemDetails::internal().into_response()
            });
        }
        Err(failure) => failure,
    };
    let mut response = match failure.is_answered().then(|| view.take_response()) {
        Some(Some(response)) => response,
        _ => failure_response(&failure),
    };
    refuse_interim(&mut response, version);
    if let Some(withheld) = withheld_behind(&failure, response.status()) {
        file(withheld, view.served_address().unwrap_or_default());
    }
    response
}

/// What a `status` answer keeps from the client of `failure`: its chain
/// behind a `5xx` — never a refusal's, which its decider filed, nor a bare
/// problem's, which says it all — or the chain `.opaque()` kept, read off the
/// error the edge renders ([`crate::error::withheld_behind`]).
fn withheld_behind(failure: &Failure, status: StatusCode) -> Option<Withheld> {
    if !status.is_server_error() || is_refusal(failure) {
        return None;
    }
    crate::error::withheld_behind(failure.error(), status)
}

/// What a failure the view holds no answer to renders: an exception filter's
/// problem, or the edge's one rule.
fn failure_response(failure: &Failure) -> Response {
    match caught_problem(failure) {
        Some(problem) => problem_response(problem),
        None => unanswered(failure),
    }
}

/// What a failure no layer answered renders: a refusal, a problem in its
/// structured form — a pipe's refusal carries one — the request's own body that
/// could not be read, anything else the opaque `500`, a decode failure among
/// them: an interceptor's, an upstream's answer or a stored value that did not
/// decode is the server's failure.
fn unanswered(failure: &Failure) -> Response {
    if let Some(denial) = failure.find::<Denial>() {
        return denial_response(denial);
    }
    if let Some(problem) = failure.find::<Problem>() {
        return problem_response(problem);
    }
    if let Some(error) = failure.find::<HttpError>() {
        return error.rendered_ref();
    }
    body_refusal(failure.error()).unwrap_or_else(|| ProblemDetails::internal().into_response())
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError};
    use std::time::Duration;

    use http::{Method, StatusCode, header};
    use nest_rs_core::__private::{
        GlobalLayers, HandlerDeclaration, MetaLevels, SiteDeclaration, SiteLayers, compose_site,
        declare_handler,
    };
    use nest_rs_core::{Container, Posture};
    use nest_rs_database::{Executor, OpenUnit, Settlement};
    use tokio::time::Instant;

    use super::*;
    use crate::endpoint::endpoint_fn;

    struct Routes;

    static ROUTE: Handler = declare_handler::<Routes>(HandlerDeclaration {
        unit: crate::unit::REQUEST,
        host_name: "Routes",
        method: "route",
        address: "/x",
        posture: Posture::Gated,
        meta: MetaLevels::default,
    });

    /// A binding recording each unit it opens and how each settled, settling
    /// on a task of its own after `takes`, answering `answer`.
    struct Recording {
        takes: Duration,
        answer: Settlement,
        units: Mutex<Vec<(TransactionPolicy, Option<Instant>)>>,
        settled: Arc<Mutex<Vec<bool>>>,
    }

    impl Recording {
        fn new(takes: Duration, answer: Settlement) -> Arc<Self> {
            Arc::new(Self {
                takes,
                answer,
                units: Mutex::default(),
                settled: Arc::default(),
            })
        }

        fn units(&self) -> Vec<(TransactionPolicy, Option<Instant>)> {
            self.units
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        fn settled(&self) -> Vec<bool> {
            self.settled
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    struct Nowhere;

    impl Executor for Nowhere {
        fn holds(&self) -> nest_rs_database::Holds<'_> {
            nest_rs_database::Holds::Pool(self)
        }
    }

    impl nest_rs_database::HeldPool for Nowhere {
        fn transaction(&self) -> Arc<dyn nest_rs_database::AtomicBlock> {
            unreachable!("no test opens a block on this handle")
        }

        fn outbox(&self) -> Option<&dyn nest_rs_database::OutboxKept> {
            None
        }
    }

    struct Opened {
        takes: Duration,
        answer: Settlement,
        settled: Arc<Mutex<Vec<bool>>>,
    }

    impl UnitOfWork for Recording {
        fn open(&self, spec: &UnitSpec) -> std::result::Result<Box<dyn OpenUnit>, UnhonouredError> {
            self.units
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((spec.policy, spec.deadline));
            Ok(Box::new(Opened {
                takes: self.takes,
                answer: self.answer,
                settled: Arc::clone(&self.settled),
            }))
        }

        fn settle_net(&self) -> Duration {
            Duration::from_secs(16)
        }
    }

    impl OpenUnit for Opened {
        fn executor(&self) -> Arc<dyn Executor> {
            Arc::new(Nowhere)
        }

        fn settle(
            self: Box<Self>,
            ok: bool,
        ) -> std::pin::Pin<Box<dyn Future<Output = Settlement> + Send>> {
            let Self {
                takes,
                answer,
                settled,
            } = *self;
            settled
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(ok);
            let settling = tokio::spawn(async move {
                tokio::time::sleep(takes).await;
                answer
            });
            Box::pin(async move { settling.await.unwrap_or(Settlement::Settled) })
        }
    }

    /// A site running nothing but its tail, inside `unit`'s units by `policy`.
    fn site(
        unit: &Arc<Recording>,
        policy: UnitPolicy,
        tail: impl Endpoint,
    ) -> SiteEndpoint<EndpointTail> {
        let chains = compose_site(
            &Container::default(),
            &ROUTE,
            &SiteDeclaration {
                layers: SiteLayers::default,
                global: GlobalLayers::NONE,
                guard_stage: None,
                class_gate: None,
            },
            None,
        )
        .expect("the site composes");
        let unit: Arc<dyn UnitOfWork> = Arc::clone(unit) as Arc<dyn UnitOfWork>;
        let tail = EndpointTail::new(BoxEndpoint::new(tail), &chains);
        SiteEndpoint::new(&ROUTE, chains, Some((unit, policy)), tail)
    }

    /// A `method` request whose edge set its deadline one second from now.
    fn under_a_deadline(method: Method) -> (Request, RequestDeadline) {
        let deadline = RequestDeadline::new(
            Instant::now() + Duration::from_secs(1),
            Duration::from_secs(1),
        );
        let req = Request::builder()
            .method(method)
            .extension(deadline.clone())
            .finish();
        (req, deadline)
    }

    fn answering_after(after: Duration, status: StatusCode) -> impl Endpoint {
        endpoint_fn(move |_req| async move {
            tokio::time::sleep(after).await;
            Ok(Response::builder().status(status).finish())
        })
    }

    #[tokio::test(start_paused = true)]
    async fn a_commit_past_the_deadline_answers_the_handlers_status() {
        let started = Instant::now();
        let unit = Recording::new(Duration::from_secs(2), Settlement::Settled);
        let (req, deadline) = under_a_deadline(Method::POST);
        let answered = site(
            &unit,
            UnitPolicy::ByMethod,
            answering_after(Duration::from_millis(500), StatusCode::CREATED),
        )
        .call(req)
        .await
        .expect("answers");
        assert_eq!(
            answered.status(),
            StatusCode::CREATED,
            "never a 503 for a write that landed"
        );
        assert_eq!(started.elapsed(), Duration::from_millis(2500));
        assert_eq!(
            deadline.unit_net(),
            Some(Duration::from_secs(16)),
            "the edge waits the unit's net past the deadline"
        );
        assert_eq!(
            unit.units(),
            [(TransactionPolicy::PerUnit, Some(deadline.at()))]
        );
        assert_eq!(unit.settled(), [true]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_body_past_the_deadline_is_cut_and_answered_503_with_a_retry_after() {
        let started = Instant::now();
        let unit = Recording::new(Duration::from_secs(5), Settlement::Settled);
        let (req, _) = under_a_deadline(Method::POST);
        let answered = site(
            &unit,
            UnitPolicy::ByMethod,
            answering_after(Duration::from_secs(30), StatusCode::CREATED),
        )
        .call(req)
        .await
        .expect("a cut body is an answer");
        assert_eq!(answered.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            answered
                .headers()
                .get(header::RETRY_AFTER)
                .map(|v| v.as_bytes()),
            Some(b"1".as_slice()),
            "honest now: nothing it ran committed"
        );
        assert_eq!(
            started.elapsed(),
            Duration::from_secs(1),
            "answered at the deadline, its rollback left to the driver"
        );
        assert_eq!(unit.settled(), [false]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_request_carrying_units_runs_on_the_pool_and_leaves_its_cut_to_them() {
        let started = Instant::now();
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        let (req, deadline) = under_a_deadline(Method::POST);
        let answered = site(
            &unit,
            UnitPolicy::Carried,
            answering_after(Duration::from_secs(3), StatusCode::CREATED),
        )
        .call(req)
        .await
        .expect("answers");
        assert_eq!(answered.status(), StatusCode::CREATED);
        assert_eq!(
            started.elapsed(),
            Duration::from_secs(3),
            "not cut here: the units it carries cut their own bodies"
        );
        assert_eq!(deadline.unit_net(), None, "nor taken over");
        assert_eq!(
            unit.units(),
            [(TransactionPolicy::Pool, None)],
            "a POST, yet its own unit is the pool"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_commit_in_doubt_answers_500_without_a_retry_after() {
        let unit = Recording::new(
            Duration::from_millis(100),
            Settlement::Unhonoured(UnhonouredError::IN_DOUBT),
        );
        let (req, _) = under_a_deadline(Method::POST);
        let answered = site(
            &unit,
            UnitPolicy::ByMethod,
            answering_after(Duration::from_millis(100), StatusCode::CREATED),
        )
        .call(req)
        .await
        .expect("answers");
        assert_eq!(answered.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(answered.headers().get(header::RETRY_AFTER).is_none());
    }

    #[tokio::test]
    async fn a_safe_method_runs_on_the_pool_and_an_error_status_rolls_back() {
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        for (method, status, policy, commits) in [
            (Method::GET, StatusCode::OK, TransactionPolicy::Pool, true),
            (
                Method::POST,
                StatusCode::SEE_OTHER,
                TransactionPolicy::PerUnit,
                true,
            ),
            (
                Method::POST,
                StatusCode::NOT_FOUND,
                TransactionPolicy::PerUnit,
                false,
            ),
            (
                Method::DELETE,
                StatusCode::INTERNAL_SERVER_ERROR,
                TransactionPolicy::PerUnit,
                false,
            ),
        ] {
            let answered = site(
                &unit,
                UnitPolicy::ByMethod,
                answering_after(Duration::ZERO, status),
            )
            .call(Request::builder().method(method.clone()).finish())
            .await
            .expect("answers");
            assert_eq!(answered.status(), status, "{method}");
            assert_eq!(
                unit.units().last().map(|unit| unit.0),
                Some(policy),
                "{method}"
            );
            assert_eq!(unit.settled().last(), Some(&commits), "{method} {status}");
        }
    }

    #[tokio::test]
    async fn an_interim_status_is_answered_500_and_rolls_its_unit_back() {
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        for (status, version, answers, commits) in [
            (
                StatusCode::CONTINUE,
                Version::HTTP_11,
                StatusCode::INTERNAL_SERVER_ERROR,
                false,
            ),
            (
                StatusCode::EARLY_HINTS,
                Version::HTTP_11,
                StatusCode::INTERNAL_SERVER_ERROR,
                false,
            ),
            (
                StatusCode::SWITCHING_PROTOCOLS,
                Version::HTTP_11,
                StatusCode::SWITCHING_PROTOCOLS,
                true,
            ),
            (
                StatusCode::SWITCHING_PROTOCOLS,
                Version::HTTP_10,
                StatusCode::INTERNAL_SERVER_ERROR,
                false,
            ),
            (
                StatusCode::SWITCHING_PROTOCOLS,
                Version::HTTP_2,
                StatusCode::INTERNAL_SERVER_ERROR,
                false,
            ),
        ] {
            let mut req = Request::builder().method(Method::POST).finish();
            req.head_mut().version = version;
            let answered = site(
                &unit,
                UnitPolicy::ByMethod,
                answering_after(Duration::ZERO, status),
            )
            .call(req)
            .await
            .expect("answers");
            assert_eq!(answered.status(), answers, "{status} {version:?}");
            assert_eq!(
                unit.settled().last(),
                Some(&commits),
                "{status} {version:?}"
            );
        }
    }

    /// What `tail` leaves in a fresh view of a `POST`, and the outcome it ran to.
    async fn run_tail(tail: &EndpointTail, version: Version) -> (Outcome, Option<StatusCode>) {
        let mut req = Request::builder().method(Method::POST).finish();
        req.head_mut().version = version;
        let mut view = HttpView::new(req);
        let outcome = {
            let mut cx = new_unit_context(&ROUTE, &mut view, None, None);
            Running(tail).call(&mut cx).await
        };
        (outcome, view.response().map(Response::status))
    }

    #[tokio::test]
    async fn an_interim_answer_fails_its_unit_with_the_500_in_the_view() {
        let logs = nest_rs_testing::LogCapture::install();
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        let hinting = site(
            &unit,
            UnitPolicy::ByMethod,
            answering_after(Duration::ZERO, StatusCode::EARLY_HINTS),
        );

        let (outcome, held) = run_tail(&hinting.tail, Version::HTTP_11).await;

        let failure = outcome.expect_err("an interim answer fails its unit");
        assert!(failure.is_answered());
        assert_eq!(
            failure.find::<HttpError>().map(HttpError::status),
            Some(StatusCode::INTERNAL_SERVER_ERROR)
        );
        assert_eq!(held, Some(StatusCode::INTERNAL_SERVER_ERROR));
        logs.expect_one(
            crate::target::HTTP,
            "a response carried an interim status; answered 500",
        );

        let switching = site(
            &unit,
            UnitPolicy::ByMethod,
            answering_after(Duration::ZERO, StatusCode::SWITCHING_PROTOCOLS),
        );
        let (outcome, held) = run_tail(&switching.tail, Version::HTTP_11).await;
        assert!(outcome.is_ok(), "an HTTP/1.1 upgrade is a success");
        assert_eq!(held, Some(StatusCode::SWITCHING_PROTOCOLS));
    }

    /// What the ledger refused with, the operator's words alone.
    const LEDGER: &str = "the ledger at the eu-west warehouse refused";

    /// An error whose status is interim, over a chain the client is never told.
    fn hinted() -> HttpError {
        HttpError::new(std::io::Error::other(LEDGER), StatusCode::EARLY_HINTS)
    }

    /// The one `request failed` line `logs` holds files the ledger's chain.
    fn filed_the_ledger(logs: &nest_rs_testing::LogCapture) {
        let failed = logs.expect_one(crate::target::HTTP, "request failed");
        assert_eq!(failed.level, "error", "{failed:#?}");
        assert_eq!(
            failed.field("error").as_deref(),
            Some(LEDGER),
            "{failed:#?}"
        );
    }

    #[tokio::test]
    async fn an_error_rendering_an_interim_status_goes_on_as_the_500_keeping_its_chain() {
        let logs = nest_rs_testing::LogCapture::install();
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        let refused = site(
            &unit,
            UnitPolicy::ByMethod,
            endpoint_fn(|_req| async { Err(hinted()) }),
        )
        .call(Request::builder().method(Method::POST).finish())
        .await
        .expect_err("the edge renders it");
        assert_eq!(refused.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(unit.settled(), [false]);
        logs.expect_none(crate::target::HTTP, "request failed");

        assert_eq!(refused.answer().status(), StatusCode::INTERNAL_SERVER_ERROR);
        filed_the_ledger(&logs);
    }

    #[tokio::test]
    async fn a_handlers_error_rendering_an_interim_status_is_the_500_its_layers_read() {
        let logs = nest_rs_testing::LogCapture::install();
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        let failing = site(
            &unit,
            UnitPolicy::ByMethod,
            endpoint_fn(|_req| async { Err(hinted()) }),
        );
        let mut view = HttpView::new(Request::builder().method(Method::POST).finish());
        let outcome = {
            let mut cx = new_unit_context(&ROUTE, &mut view, None, None);
            Running(&failing.tail).call(&mut cx).await
        };
        let failure = outcome.expect_err("the handler failed");
        assert_eq!(
            failure.find::<HttpError>().map(HttpError::status),
            Some(StatusCode::EARLY_HINTS),
            "the handler's own error, for the filters"
        );
        assert_eq!(
            view.response().map(Response::status),
            Some(StatusCode::INTERNAL_SERVER_ERROR)
        );

        let answered = render(&ROUTE, &mut view, Err(failure), Version::HTTP_11);
        assert_eq!(answered.status(), StatusCode::INTERNAL_SERVER_ERROR);
        filed_the_ledger(&logs);
    }

    #[test]
    fn a_failure_no_layer_answered_never_renders_an_interim_status() {
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        let failing = site(
            &unit,
            UnitPolicy::ByMethod,
            endpoint_fn(|_req| async { Err(hinted()) }),
        );
        let mut view = HttpView::new(Request::builder().method(Method::POST).finish());
        {
            let mut cx = new_unit_context(&ROUTE, &mut view, None, None);
            let answered = Running(&failing.tail).answer_failure(&mut cx, &Failure::from(hinted()));
            assert!(answered.is_some());
        }
        assert_eq!(
            view.response().map(Response::status),
            Some(StatusCode::INTERNAL_SERVER_ERROR)
        );
    }

    #[test]
    fn a_layers_interim_answer_to_a_failure_files_the_chain_behind_the_500() {
        let logs = nest_rs_testing::LogCapture::install();
        let mut view = HttpView::new(Request::builder().method(Method::POST).finish());
        let settled = view.respond(Response::builder().status(StatusCode::EARLY_HINTS).finish());
        let failure = Failure::from(HttpError::new(
            std::io::Error::other(LEDGER),
            StatusCode::BAD_GATEWAY,
        ))
        .answered(settled);

        let answered = render(&ROUTE, &mut view, Err(failure), Version::HTTP_11);
        assert_eq!(answered.status(), StatusCode::INTERNAL_SERVER_ERROR);
        filed_the_ledger(&logs);
    }

    #[test]
    fn a_unit_settled_without_a_response_is_answered_500_naming_its_site() {
        let logs = nest_rs_testing::LogCapture::install();
        let mut view = HttpView::new(Request::builder().finish());

        let answered = render(
            &ROUTE,
            &mut view,
            Ok(nest_rs_core::__private::settled()),
            Version::HTTP_11,
        );

        assert_eq!(answered.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let line = logs.expect_one(
            crate::target::HTTP,
            "a unit settled without a response; answered 500",
        );
        assert_eq!(line.level, "error");
        assert_eq!(line.field("site").as_deref(), Some(ROUTE.address()));
    }

    #[tokio::test]
    /// A site running no layer renders its error inside its unit and hands it
    /// on, its unit rolled back, to the edge, which files it naming the route:
    /// the endpoint took the request whole, so the site holds no route to name.
    async fn a_handler_error_rolls_back_and_goes_on_to_the_edge() {
        let unit = Recording::new(Duration::ZERO, Settlement::Settled);
        let failing = endpoint_fn(|_req| async {
            Err(HttpError::from(Problem::new(
                409,
                nest_rs_core::code::CONFLICT,
            )))
        });
        let refused = site(&unit, UnitPolicy::ByMethod, failing)
            .call(Request::builder().method(Method::POST).finish())
            .await
            .expect_err("the edge renders it");
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        assert_eq!(refused.answer().status(), StatusCode::CONFLICT);
        assert_eq!(unit.settled(), [false]);
    }

    /// What a layer fails a unit with and none answers: a pipe's refusal is
    /// found as the problem it carries, wherever it was wrapped; a decode
    /// failure — the framework's own report of one included, which a queue's
    /// push or a stored value raises too — is no word of the client's.
    #[test]
    fn a_failure_no_layer_answered_is_read_for_its_problem_alone() {
        use nest_rs_core::DecodeError;
        use nest_rs_pipes::PipeError;

        let refused = PipeError::new("must be a valid UUID");
        assert_eq!(
            unanswered(&Failure::from(refused.clone())).status(),
            StatusCode::BAD_REQUEST
        );
        let wrapped = nest_rs_core::anyhow::Error::from(refused).context("reading the cursor");
        assert_eq!(
            unanswered(&Failure::new(wrapped)).status(),
            StatusCode::BAD_REQUEST
        );

        let decode = || serde_json::from_str::<u64>(r#""sk_live_51H""#).expect_err("no number");
        assert_eq!(
            unanswered(&Failure::from(DecodeError::from(decode()))).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            unanswered(&Failure::from(decode())).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            unanswered(&Failure::from(Problem::from(DecodeError::from(decode())))).status(),
            StatusCode::BAD_REQUEST
        );
    }
}
