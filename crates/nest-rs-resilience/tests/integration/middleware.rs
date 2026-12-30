//! Covers `src/middleware.rs`: an app's own reqwest client under a policy sends
//! again what the HTTP method or an `Idempotency-Key` declares idempotent, each
//! attempt a client operation numbered by its resend count, never sends again
//! what it does not, and is refused at once — never sent — while the breaker
//! is open or once its rate has no token free, but for a request whose token
//! comes within the rate's wait, which waits for it; the rate counts a redirect
//! the client follows inside the attempt that met it, and one it will not
//! follow is a failure. It gives each attempt up
//! at its unit's deadline, and tells what an attempt failed on in the retry's
//! line and the breaker's opening: a status by its code, a transport failure
//! without the URL it was sent to, a reqwest error an app's error holds behind
//! a pointer as one it names bare, and a body the client's policy gave up as
//! that policy's timeout. The response it hands back is reqwest's
//! own, its body read as it comes and holding the run's slot, the breaker's
//! verdict and what its head left of the attempt's bound — counted from its
//! send, never from its wait for a token — until it ends: the time its reads
//! wait for the dependency, never the time its caller takes, and a read the
//! health edge cuts with the indicator making it a timeout.
//! What its policy tells a subscription of all this names no method: a retry
//! as its line files it, a timeout before the retry it earns, a body given up
//! as the timeout it is, and one the dependency cut short, or dropped by its
//! caller with a read waiting past the bound, by the breaker's opening alone.

use std::convert::Infallible;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use nest_rs_core::client_operation::{ClientOperation, HTTP_REQUEST_RESEND_COUNT, SERVER_PORT};
use nest_rs_core::{Correlation, Instance, Problem, code, injectable, instance, module};
use nest_rs_health::{
    HealthConfig, HealthModule, HealthService, IndicatorStatus, ProbeKind, indicators,
};
use nest_rs_reqwest::ReqwestMiddleware;
use nest_rs_resilience::{
    BreakerPhase, BreakerState, ResilienceConfig, ResilienceError, ResilienceEvent,
    ResilienceMiddleware, ResilienceModule, ResiliencePolicy, ResilienceRefusal, TARGET, resilient,
};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::{
    HeadlessApp, HttpsPeer, LogCapture, PeerAnswer, TestAuthority, TestCertificate,
};
use reqwest::StatusCode;
use reqwest_middleware::ClientWithMiddleware;

use crate::{held, policy, quiet, told};

/// The authority the peer's certificate chains to, and the client trusts.
static AUTHORITY: LazyLock<TestAuthority> = LazyLock::new(TestAuthority::new);

static CERTIFICATE: LazyLock<TestCertificate> = LazyLock::new(|| AUTHORITY.server(&["127.0.0.1"]));

/// What every request asks the peer for.
const PARCEL: &str = "/parcels/42";

/// A peer answering `script` in turn, then `200` to every request after it.
async fn answering<const N: usize>(script: [PeerAnswer; N]) -> HttpsPeer {
    HttpsPeer::answering(
        &CERTIFICATE,
        script.into_iter().chain([PeerAnswer::status(200)]),
    )
    .await
}

/// The value of the header `name` on the request `peer` read `nth`.
fn header(peer: &HttpsPeer, nth: usize, name: &str) -> Option<String> {
    peer.requests()[nth].header(name).map(str::to_owned)
}

/// A client trusting the peer's authority, under `policy`, each attempt traced.
fn client<I: Instance>(policy: Arc<ResiliencePolicy<I>>) -> ClientWithMiddleware {
    client_following(policy, reqwest::redirect::Policy::default())
}

/// [`client`], following the redirects `redirects` lets it follow.
fn client_following<I: Instance>(
    policy: Arc<ResiliencePolicy<I>>,
    redirects: reqwest::redirect::Policy,
) -> ClientWithMiddleware {
    let authority =
        reqwest::Certificate::from_pem(AUTHORITY.pem().as_bytes()).expect("the authority");
    let client = reqwest::Client::builder()
        .tls_certs_only([authority])
        .redirect(redirects)
        .build()
        .expect("a client");
    reqwest_middleware::ClientBuilder::new(client)
        .with(ResilienceMiddleware::new(policy))
        .with(ReqwestMiddleware::new())
        .build()
}

/// Two retries, each waiting a millisecond or two: the subject is what is sent
/// again, never how long it waits.
fn retrying() -> ResilienceConfig {
    ResilienceConfig {
        retries: Some(2),
        backoff_first: Duration::from_millis(1),
        backoff_ceiling: Duration::from_millis(2),
        ..quiet()
    }
}

/// A policy whose breaker opens on its first failure, its retries none.
fn opening() -> ResilienceConfig {
    ResilienceConfig {
        breaker_window: Some(1),
        breaker_failures: 1,
        ..quiet()
    }
}

/// The policy's refusal a request ended on.
fn refusal(error: &reqwest_middleware::Error) -> &ResilienceError<Infallible> {
    let reqwest_middleware::Error::Middleware(error) = error else {
        panic!("the policy refused: {error:?}");
    };
    error
        .downcast_ref::<ResilienceError<Infallible>>()
        .expect("the policy's refusal")
}

/// Each request's server port and resend count, as the trace middleware
/// records them.
static RECORDED: Mutex<Vec<(Option<String>, Option<String>)>> = Mutex::new(Vec::new());

fn capture(operation: &ClientOperation<'_>) {
    let attribute = |name: &str| {
        operation
            .attributes()
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.to_string())
    };
    RECORDED
        .lock()
        .expect("the recorded")
        .push((attribute(SERVER_PORT), attribute(HTTP_REQUEST_RESEND_COUNT)));
}

#[tokio::test]
async fn an_idempotent_request_is_sent_again_each_attempt_numbered_by_its_resend_count() {
    nest_rs_core::__private::set_client_recorder(capture, true);
    let peer = answering([PeerAnswer::status(503), PeerAnswer::status(502)]).await;
    let (_app, policy) = policy(retrying()).await;
    let unit = Correlation::minted(None);

    let answered = nest_rs_core::with_request_scope(None, unit, async {
        client(policy).get(peer.url(PARCEL)).send().await
    })
    .await
    .expect("answered");

    assert_eq!(
        answered.status(),
        StatusCode::OK,
        "the third attempt answered"
    );
    assert_eq!(peer.requests().len(), 3);
    let parents: Vec<_> = (0..3)
        .map(|nth| header(&peer, nth, "traceparent").expect("a traceparent"))
        .collect();
    assert!(
        parents[0] != parents[1] && parents[1] != parents[2],
        "each attempt is a span of its own: {parents:?}"
    );
    let port = peer.port().to_string();
    let resent: Vec<Option<String>> = RECORDED
        .lock()
        .expect("the recorded")
        .iter()
        .filter(|(server, _)| server.as_deref() == Some(port.as_str()))
        .map(|(_, resent)| resent.clone())
        .collect();
    assert_eq!(resent, [None, Some("1".to_owned()), Some("2".to_owned())]);
}

#[tokio::test]
async fn a_request_not_declared_idempotent_is_sent_once_and_its_answer_returned() {
    let peer = answering([PeerAnswer::status(503)]).await;
    let (_app, policy) = policy(retrying()).await;

    let answered = client(policy)
        .post(peer.url(PARCEL))
        .body("a parcel")
        .send()
        .await
        .expect("answered");

    assert_eq!(answered.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        peer.requests().len(),
        1,
        "a POST could create the parcel twice"
    );
}

#[tokio::test]
async fn a_request_carrying_an_idempotency_key_is_sent_again_with_its_body() {
    let peer = answering([PeerAnswer::status(500)]).await;
    let (_app, policy) = policy(retrying()).await;

    let answered = client(policy)
        .post(peer.url(PARCEL))
        .header(
            "idempotency-key",
            "\"8e03978e-40d5-43e8-bc93-6894a57f9324\"",
        )
        .body("a parcel")
        .send()
        .await
        .expect("answered");

    assert_eq!(answered.status(), StatusCode::OK);
    assert_eq!(peer.requests().len(), 2);
    assert_eq!(
        header(&peer, 1, "content-length").as_deref(),
        Some("8"),
        "the body is sent again whole"
    );
    assert!(
        peer.requests()[1].line.starts_with("POST "),
        "the method is kept"
    );
}

#[tokio::test]
async fn a_query_is_idempotent_and_sent_again() {
    let peer = answering([PeerAnswer::status(502)]).await;
    let (_app, policy) = policy(retrying()).await;

    let answered = client(policy)
        .request(reqwest::Method::QUERY, peer.url(PARCEL))
        .body("status:shipped")
        .send()
        .await
        .expect("answered");

    assert_eq!(answered.status(), StatusCode::OK);
    assert_eq!(peer.requests().len(), 2);
}

#[tokio::test]
async fn a_wait_asked_past_the_backoffs_ceiling_ends_the_run_with_that_answer() {
    let peer = answering([PeerAnswer::status(429).header("retry-after", "3600")]).await;
    let (_app, policy) = policy(retrying()).await;

    let answered = client(policy)
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("answered");

    assert_eq!(answered.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        peer.requests().len(),
        1,
        "the peer asked an hour; the policy waits 2 ms at most"
    );
}

/// A `503` carrying a body asks its wait as a bodiless one does: the retry is
/// decided for the second its `Retry-After` says, stretched by a fifth at
/// most, where the policy's own backoff is a millisecond or two. The wait
/// itself is not sat through here: the retry's event says it as it is decided.
#[tokio::test]
async fn a_wait_asked_by_a_503_carrying_a_body_is_the_wait_before_its_retry() {
    const ASKED: Duration = Duration::from_secs(1);
    let busy = PeerAnswer::body(503, "busy").header("retry-after", ASKED.as_secs().to_string());
    let peer = answering([busy]).await;
    let (_app, policy) = policy(ResilienceConfig {
        backoff_ceiling: 2 * ASKED,
        ..retrying()
    })
    .await;
    let mut events = policy.events();
    let url = peer.url(PARCEL);
    let sending = tokio::spawn(async move { client(policy).get(url).send().await });

    let decided = tokio::time::timeout(Duration::from_secs(60), events.next())
        .await
        .expect("the retry is decided as the 503's head comes");
    let Some(ResilienceEvent::Retry { wait, error, .. }) = decided else {
        panic!("the retry after the 503: {decided:?}");
    };
    sending.abort();

    assert!(
        (ASKED..=ASKED.mul_f64(1.2)).contains(&wait),
        "the second the peer asked, never the backoff's two milliseconds: {wait:?}"
    );
    assert_eq!(error.as_deref(), Some("the dependency answered 503"));
    assert_eq!(peer.requests().len(), 1);
}

#[tokio::test]
async fn a_client_error_is_the_dependencys_answer_and_never_sent_again() {
    let peer = answering([PeerAnswer::status(404)]).await;
    let (_app, policy) = policy(retrying()).await;

    let answered = client(policy)
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("answered");

    assert_eq!(answered.status(), StatusCode::NOT_FOUND);
    assert_eq!(peer.requests().len(), 1);
}

#[tokio::test]
async fn an_open_breaker_refuses_the_request_unsent_with_the_503_every_edge_answers() {
    let peer = answering([PeerAnswer::status(500)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        breaker_window: Some(1),
        breaker_failures: 1,
        breaker_open: Duration::from_secs(30),
        ..quiet()
    })
    .await;
    let client = client(Arc::clone(&policy));

    let failed = client.get(peer.url(PARCEL)).send().await.expect("answered");
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let most = crate::breaker_wait(&policy);
    let refused = client
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("the breaker opened on the 500");
    let least = crate::breaker_wait(&policy);
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Open { .. },
                ..
            }
        ),
        "{refused:?}"
    );
    let problem = nest_rs_core::__private::find_in_chain::<Problem>(&refused)
        .expect("the problem rides the chain");
    assert_eq!((problem.status(), problem.code()), (503, code::UNAVAILABLE));
    assert!(
        problem
            .retry_after()
            .is_some_and(|told| (least..=most).contains(&u64::from(told))),
        "the breaker's wait as it refused, {least} to {most} s: {problem:?}"
    );
    assert_eq!(peer.requests().len(), 1, "a refused request is never sent");
}

#[tokio::test]
async fn every_request_sent_counts_against_the_rate_limit_a_resend_included() {
    let peer = answering([PeerAnswer::status(503)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        rate_limit: Some(2),
        ..retrying()
    })
    .await;
    let client = client(policy);

    let answered = client.get(peer.url(PARCEL)).send().await.expect("answered");
    assert_eq!(answered.status(), StatusCode::OK, "the resend answered");

    let refused = client
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("the resend took the window's last request");
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Limited { .. },
                ..
            }
        ),
        "{refused:?}"
    );
    let problem = nest_rs_core::__private::find_in_chain::<Problem>(&refused)
        .expect("the problem rides the chain");
    assert_eq!((problem.status(), problem.code()), (503, code::UNAVAILABLE));
    assert!(
        problem
            .retry_after()
            .is_some_and(|seconds| (1..=60).contains(&seconds)),
        "the time left of the minute's window the first request opened: {problem:?}"
    );
    assert_eq!(
        peer.requests().len(),
        2,
        "a request the rate refuses is never sent"
    );
}

/// How often the bucket of the test below gains its one token, and the
/// longest a request waits for one.
const TOKEN_EVERY: Duration = Duration::from_millis(200);

/// The rate is a bucket of tokens under the middleware too: its one token
/// spent, the next request waits for the token due within the rate's wait and
/// is sent, and a third, whose token comes after that one's, past the wait, is
/// refused unsent with the `503` every edge answers, told the time to it.
#[tokio::test]
async fn a_request_finding_no_token_waits_for_one_within_the_rates_wait_and_is_refused_one_past_it()
{
    let clock = StillClock::hold();
    let peer = answering([]).await;
    let (_app, policy) = policy(ResilienceConfig {
        rate_limit: Some(1),
        rate_window: TOKEN_EVERY,
        rate_wait: Some(TOKEN_EVERY),
        ..quiet()
    })
    .await;
    let client = client(policy);
    let send = || client.get(peer.url(PARCEL)).send();

    // Polled in this order, each meets the bucket as the one before left it.
    // The third is refused for arriving while the second waits.
    let began = tokio::time::Instant::now();
    let (sent, waited, refused, ()) = tokio::join!(send(), send(), send(), async {
        clock.until(|| peer.requests().len() == 1).await;
        clock.pass(TOKEN_EVERY - Duration::from_millis(1)).await;
        assert_eq!(peer.requests().len(), 1, "its token has not come");
        clock.pass(Duration::from_millis(2)).await;
    });
    let took = began.elapsed();

    let sent = sent.expect("the bucket's one token");
    let waited = waited.expect("the next token came within the wait");
    assert_eq!(
        (sent.status(), waited.status()),
        (StatusCode::OK, StatusCode::OK)
    );
    assert!(
        took >= TOKEN_EVERY,
        "a request is not sent before its token: {took:?}"
    );
    let refused = refused.expect_err("its token comes after the waiting request's");
    let ResilienceError::Refused {
        refusal: ResilienceRefusal::Limited { retry_after, .. },
        ..
    } = refusal(&refused)
    else {
        panic!("the rate refused: {refused:?}");
    };
    assert!(
        TOKEN_EVERY < *retry_after && *retry_after <= 2 * TOKEN_EVERY,
        "the time to its token, the second from the one taken: {retry_after:?}"
    );
    let problem = nest_rs_core::__private::find_in_chain::<Problem>(&refused)
        .expect("the problem rides the chain");
    assert_eq!(
        (problem.status(), problem.code(), problem.retry_after()),
        (503, code::UNAVAILABLE, Some(1)),
        "that time in whole seconds: {problem:?}"
    );
    assert_eq!(
        peer.requests().len(),
        2,
        "a request the rate refuses is never sent"
    );
}

/// Where the peer's redirect sends a request.
const MOVED: &str = "/parcels/43";

/// The rate counts attempts: a redirect the client follows goes out inside the
/// attempt that met it, so the dependency is sent two requests for the one
/// attempt counted.
#[tokio::test]
async fn a_redirect_the_client_follows_is_sent_inside_the_attempt_and_counted_with_it() {
    let peer = answering([PeerAnswer::status(307).header("location", MOVED)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        rate_limit: Some(1),
        ..quiet()
    })
    .await;
    let client = client(policy);

    let answered = client.get(peer.url(PARCEL)).send().await.expect("answered");
    assert_eq!(answered.status(), StatusCode::OK, "the redirect, followed");
    let sent: Vec<String> = peer.requests().into_iter().map(|head| head.line).collect();
    assert_eq!(
        sent,
        [
            format!("GET {PARCEL} HTTP/1.1"),
            format!("GET {MOVED} HTTP/1.1")
        ],
        "the request and its redirect, in one attempt"
    );

    let refused = client
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("the window's one attempt was taken");
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Limited { .. },
                ..
            }
        ),
        "{refused:?}"
    );
    assert_eq!(peer.requests().len(), 2);
}

/// A client following no redirect hands it back as the dependency's answer, so
/// each request the dependency is sent is an attempt the rate counts.
#[tokio::test]
async fn a_client_following_no_redirect_sends_each_request_as_an_attempt_of_its_own() {
    let peer = answering([PeerAnswer::status(307).header("location", MOVED)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        rate_limit: Some(1),
        ..quiet()
    })
    .await;
    let client = client_following(policy, reqwest::redirect::Policy::none());

    let moved = client.get(peer.url(PARCEL)).send().await.expect("answered");
    assert_eq!(moved.status(), StatusCode::TEMPORARY_REDIRECT, "the answer");
    assert_eq!(peer.requests().len(), 1);

    let refused = client
        .get(peer.url(MOVED))
        .send()
        .await
        .expect_err("the window's one attempt was taken");
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Limited { .. },
                ..
            }
        ),
        "{refused:?}"
    );
    assert_eq!(
        peer.requests().len(),
        1,
        "the request the redirect asks for, refused unsent"
    );
}

#[tokio::test]
async fn a_peer_that_never_answers_is_given_up_at_the_policys_timeout() {
    let clock = StillClock::hold();
    let peer = HttpsPeer::answering(&CERTIFICATE, [PeerAnswer::Silent]).await;
    let (_app, policy) = policy(ResilienceConfig {
        timeout: Duration::from_millis(200),
        ..quiet()
    })
    .await;

    let sent = client(policy).get(peer.url(PARCEL)).send();
    let given_up = clock
        .elapse_once(|| peer.requests().len() == 1, sent)
        .await
        .expect_err("no answer");

    assert!(
        matches!(
            refusal(&given_up),
            ResilienceError::Refused { refusal: ResilienceRefusal::TimedOut { timeout, .. }, .. } if *timeout == Duration::from_millis(200)
        ),
        "{given_up:?}"
    );
}

/// What a client does before its first wait — a request built, a handshake
/// begun — as a middleware after the policy's, which then never answers.
struct Stalling;

#[async_trait::async_trait]
impl reqwest_middleware::Middleware for Stalling {
    async fn handle(
        &self,
        _req: reqwest::Request,
        _extensions: &mut http::Extensions,
        _next: reqwest_middleware::Next<'_>,
    ) -> reqwest_middleware::Result<reqwest::Response> {
        tokio::time::advance(Duration::from_millis(3)).await;
        std::future::pending().await
    }
}

/// Each attempt of the middleware ends at its unit's deadline however long its
/// request takes to first wait, whether the request may be sent again or not:
/// the policy gives it up there, before the edge cutting the unit at that
/// deadline, and its breaker counts it.
#[tokio::test(start_paused = true)]
async fn an_attempt_slow_to_first_wait_ends_at_the_deadline_its_edge_cuts_the_unit_at() {
    for (method, sent) in [
        (reqwest::Method::GET, "a request it may send again"),
        (reqwest::Method::POST, "a request it sends once"),
    ] {
        let (_app, policy) = policy(ResilienceConfig {
            breaker_window: Some(1),
            breaker_failures: 1,
            ..retrying()
        })
        .await;
        let client = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
            .with(ResilienceMiddleware::new(Arc::clone(&policy)))
            .with(Stalling)
            .build();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
        let cut = tokio::time::timeout_at(
            deadline,
            nest_rs_core::__private::with_deadline(
                Some(deadline),
                client
                    .request(method, format!("https://127.0.0.1:1{PARCEL}"))
                    .send(),
            ),
        )
        .await;
        let Ok(Err(refused)) = cut else {
            panic!("the policy gave {sent} up at the deadline, before the edge cut it: {cut:?}");
        };
        assert!(
            matches!(refusal(&refused), ResilienceError::Refused { refusal: ResilienceRefusal::TimedOut { timeout, .. }, .. }
                if *timeout == Duration::from_millis(300)),
            "{sent}: {refused:?}"
        );
        assert!(
            matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
            "{sent}: the attempt counted in the breaker"
        );
    }
}

/// A timeout the run sends its request again after is told as it is decided,
/// before the retry it earns, whose error is the timeout's sentence; the one
/// the run ends on is told once more, as the refusal its caller is answered.
/// None names a method: no decorated one sent the request.
#[tokio::test(start_paused = true)]
async fn a_timeout_the_run_sends_again_after_is_told_before_its_retry() {
    const BOUND: Duration = Duration::from_millis(100);
    let (_app, policy) = policy(ResilienceConfig {
        timeout: BOUND,
        retries: Some(1),
        ..retrying()
    })
    .await;
    let mut events = policy.events();
    let client = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
        .with(ResilienceMiddleware::new(policy))
        .with(Stalling)
        .build();

    let given_up = client
        .get(format!("https://127.0.0.1:1{PARCEL}"))
        .send()
        .await
        .expect_err("no answer");
    let timed_out = refusal(&given_up);
    assert!(
        matches!(timed_out, ResilienceError::Refused { refusal: ResilienceRefusal::TimedOut { timeout, .. }, .. } if *timeout == BOUND),
        "{given_up:?}"
    );

    let told = told(&mut events);
    let [
        ResilienceEvent::Timeout {
            host: None,
            method: None,
            timeout: first,
            ..
        },
        ResilienceEvent::Retry {
            host: None,
            method: None,
            attempt: 1,
            error,
            ..
        },
        ResilienceEvent::Timeout {
            host: None,
            method: None,
            timeout: last,
            ..
        },
    ] = &told[..]
    else {
        panic!("a timeout, its retry, the retry's timeout: {told:?}");
    };
    assert_eq!(
        (*first, *last, error.clone()),
        (BOUND, BOUND, Some(timed_out.to_string()))
    );
}

#[tokio::test]
async fn a_middleware_added_after_the_trace_refuses_every_request_unsent_saying_so() {
    let peer = answering([]).await;
    let (_app, policy) = policy(retrying()).await;
    let authority =
        reqwest::Certificate::from_pem(AUTHORITY.pem().as_bytes()).expect("the authority");
    let misordered = reqwest_middleware::ClientBuilder::new(
        reqwest::Client::builder()
            .tls_certs_only([authority])
            .build()
            .expect("a client"),
    )
    .with(ReqwestMiddleware::new())
    .with(ResilienceMiddleware::new(policy))
    .build();

    let refused = misordered
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("the order is refused");

    assert!(
        refused
            .to_string()
            .contains("add it before, so each attempt is a client span of its own"),
        "{refused}"
    );
    assert_eq!(peer.requests().len(), 0, "nothing is sent");
}

/// A host whose decorated method sends through a client, under a policy of
/// its own.
struct Calling {
    upstream: Arc<ResiliencePolicy>,
    http: ClientWithMiddleware,
    parcel: String,
}

impl Calling {
    #[resilient(upstream)]
    async fn parcel(&self) -> Result<u16, ResilienceError<nest_rs_reqwest::ReqwestError>> {
        Ok(self.http.get(&self.parcel).send().await?.status().as_u16())
    }
}

/// A request its client's own policy sent, then refused a retry of — its
/// breaker opened by what the first attempt met — passes on a refusal its
/// dependency was sent: the method calling through it counts it a failure,
/// where a request refused before any attempt counts nowhere.
#[tokio::test]
async fn a_clients_refusal_of_a_retry_once_sent_fails_the_method_calling_through_it() {
    let peer = answering([PeerAnswer::status(503)]).await;
    let (_client_app, on_the_client) = policy(ResilienceConfig {
        breaker_window: Some(1),
        breaker_failures: 1,
        ..retrying()
    })
    .await;
    let (_app, upstream) = policy(opening()).await;
    let host = Calling {
        upstream: Arc::clone(&upstream),
        http: client(on_the_client),
        parcel: peer.url(PARCEL),
    };
    let refused = host.parcel().await;
    assert!(
        matches!(refused, Err(ResilienceError::Failed(_))),
        "{refused:?}"
    );
    assert_eq!(peer.requests().len(), 1, "sent once, its retry refused");
    assert!(
        matches!(upstream.breaker_state(), Some(BreakerState::Open { .. })),
        "{:?}",
        upstream.breaker_state()
    );
}

/// The refusal of a client whose middlewares are in the wrong order says no
/// class to the method calling through it: a failure, so the method's breaker
/// opens on it, and the `warn` it files names the order to fix.
#[tokio::test]
async fn a_misordered_clients_refusal_opens_the_breaker_of_a_method_calling_through_it() {
    let peer = answering([]).await;
    let (_client_app, on_the_client) = policy(retrying()).await;
    let (_app, upstream) = policy(opening()).await;
    let authority =
        reqwest::Certificate::from_pem(AUTHORITY.pem().as_bytes()).expect("the authority");
    let http = reqwest_middleware::ClientBuilder::new(
        reqwest::Client::builder()
            .tls_certs_only([authority])
            .build()
            .expect("a client"),
    )
    .with(ReqwestMiddleware::new())
    .with(ResilienceMiddleware::new(on_the_client))
    .build();
    let host = Calling {
        upstream: Arc::clone(&upstream),
        http,
        parcel: peer.url(PARCEL),
    };
    let logs = LogCapture::install();

    let refused = host.parcel().await;
    assert!(
        matches!(refused, Err(ResilienceError::Failed(_))),
        "{refused:?}"
    );
    assert!(
        matches!(upstream.breaker_state(), Some(BreakerState::Open { .. })),
        "{:?}",
        upstream.breaker_state()
    );
    let opened = logs
        .find(TARGET, "circuit breaker changed state")
        .into_iter()
        .find(|line| line.field("state").as_deref() == Some("open"))
        .expect("the breaker's opening is filed");
    let error = opened.field("error").unwrap_or_default();
    assert!(
        error.contains("ResilienceMiddleware was added after ReqwestMiddleware"),
        "{error}"
    );
    assert_eq!(peer.requests().len(), 0, "nothing is sent");
}

/// The tenant a client named, which a middleware writes into the request.
#[derive(Clone)]
struct TenantName(&'static str);

/// A middleware after the policy's writing the tenant a request names into
/// the client's own request, counting each request it is handed.
struct Tenant(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl reqwest_middleware::Middleware for Tenant {
    async fn handle(
        &self,
        mut req: reqwest::Request,
        extensions: &mut http::Extensions,
        next: reqwest_middleware::Next<'_>,
    ) -> reqwest_middleware::Result<reqwest::Response> {
        self.0.fetch_add(1, Ordering::Relaxed);
        if let Some(TenantName(tenant)) = extensions.get::<TenantName>().cloned() {
            let tenant = http::HeaderValue::from_str(tenant)
                .map_err(reqwest_middleware::Error::middleware)?;
            req.headers_mut().insert("x-tenant", tenant);
        }
        next.run(req, extensions).await
    }
}

/// A header a middleware after the policy's refuses for the client's own
/// request — a tenant a client named holding a newline — sent nothing: counted
/// nowhere and not sent again, so no client's input opens the breaker, and
/// the request reaches its caller as the error it is.
#[tokio::test]
async fn a_header_a_middleware_refuses_for_the_clients_request_opens_no_breaker() {
    let peer = answering([]).await;
    let (_app, policy) = policy(ResilienceConfig {
        breaker_window: Some(1),
        breaker_failures: 1,
        ..retrying()
    })
    .await;
    let handed = Arc::new(AtomicUsize::new(0));
    let authority =
        reqwest::Certificate::from_pem(AUTHORITY.pem().as_bytes()).expect("the authority");
    let http = reqwest_middleware::ClientBuilder::new(
        reqwest::Client::builder()
            .tls_certs_only([authority])
            .build()
            .expect("a client"),
    )
    .with(ResilienceMiddleware::new(Arc::clone(&policy)))
    .with(ReqwestMiddleware::new())
    .with(Tenant(Arc::clone(&handed)))
    .build();

    for _ in 0..3 {
        let refused = http
            .get(peer.url(PARCEL))
            .with_extension(TenantName("a\nb"))
            .send()
            .await;
        assert!(
            matches!(&refused, Err(reqwest_middleware::Error::Middleware(error))
                if error.is::<http::header::InvalidHeaderValue>()),
            "{refused:?}"
        );
    }
    assert_eq!(handed.load(Ordering::Relaxed), 3, "each sent once");
    assert!(
        !matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "{:?}",
        policy.breaker_state()
    );
    assert_eq!(peer.requests().len(), 0, "nothing is sent");
    let answered = http
        .get(peer.url(PARCEL))
        .with_extension(TenantName("acme"))
        .send()
        .await
        .expect("an answer");
    assert_eq!(answered.status(), StatusCode::OK);
    assert_eq!(header(&peer, 0, "x-tenant").as_deref(), Some("acme"));
}

/// A redirect the client will not follow — its `Location` of another scheme —
/// reqwest raises as a builder error once the request was sent and answered:
/// a failure of the client's policy and of the method calling through it,
/// each breaker counting it, never a request read as never built.
#[tokio::test]
async fn a_redirect_the_client_will_not_follow_fails_its_policy_and_the_method_calling_through_it()
{
    let moved = PeerAnswer::status(302).header("location", "ftp://mirror.example/parcels/42");
    let peer = answering([moved]).await;
    let (_client_app, on_the_client) = policy(opening()).await;
    let (_app, upstream) = policy(opening()).await;
    let host = Calling {
        upstream: Arc::clone(&upstream),
        http: client(Arc::clone(&on_the_client)),
        parcel: peer.url(PARCEL),
    };

    let refused = host.parcel().await;
    assert!(
        matches!(refused, Err(ResilienceError::Failed(_))),
        "{refused:?}"
    );
    assert_eq!(peer.requests().len(), 1, "sent, and answered");
    for counted in [&on_the_client, &upstream] {
        assert!(
            matches!(counted.breaker_state(), Some(BreakerState::Open { .. })),
            "{:?}",
            counted.breaker_state()
        );
    }
}

/// What the line of a retry says under the middleware, every time: it sends
/// again a transport failure, a timeout or a status judged a failure, never an
/// answer it took, so the line of an `Ok` sent again is none of its own.
const RETRYING: &str = "attempt failed; retrying the call";

/// The `error` of each line on the policy's target saying `message`, none of
/// which quotes `never`.
fn filed(logs: &LogCapture, message: &str, never: &[&str]) -> Vec<String> {
    logs.find(TARGET, message)
        .iter()
        .map(|line| {
            for value in never {
                assert!(!line.quotes(value), "`{value}` in {line:?}");
            }
            line.field("error").unwrap_or_default()
        })
        .collect()
}

/// A status a retry may cure is told by its code alone, in the line of the
/// retry it earns and in the opening of the breaker it opens: the second
/// failure opens the breaker, which refuses the retry after it.
#[tokio::test]
async fn an_answer_counted_as_a_failure_is_told_by_its_status_code_alone() {
    let peer = answering([PeerAnswer::status(503), PeerAnswer::status(502)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        breaker_window: Some(2),
        breaker_failures: 2,
        ..retrying()
    })
    .await;
    let logs = LogCapture::install();

    let refused = client(policy)
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("the second failure opened the breaker");
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Open { .. },
                ..
            }
        ),
        "{refused:?}"
    );

    let never = [PARCEL, "127.0.0.1"];
    assert_eq!(
        filed(&logs, RETRYING, &never),
        ["the dependency answered 503", "the dependency answered 502"]
    );
    assert_eq!(
        filed(&logs, "circuit breaker changed state", &never),
        ["the dependency answered 502"]
    );
}

/// A request that reached no answer is told as its failure's chain, without
/// the URL reqwest's own sentence quotes: its path and its query hold what
/// the caller sent.
#[tokio::test]
async fn a_transport_failure_is_told_as_its_chain_without_the_url_it_was_sent_to() {
    const SENT: &str = "s3cr3t";
    let closing = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let port = closing.local_addr().expect("its address").port();
    let accepting = tokio::spawn(async move {
        while let Ok((accepted, _)) = closing.accept().await {
            drop(accepted);
        }
    });
    let (_app, policy) = policy(ResilienceConfig {
        retries: Some(1),
        breaker_window: Some(1),
        breaker_failures: 1,
        ..retrying()
    })
    .await;
    let logs = LogCapture::install();

    let refused = client(policy)
        .get(format!(
            "https://127.0.0.1:{port}/parcels/{SENT}?token={SENT}"
        ))
        .send()
        .await
        .expect_err("the failure opened the breaker");
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Open { .. },
                ..
            }
        ),
        "{refused:?}"
    );
    accepting.abort();

    let never = [SENT, "/parcels", "for url"];
    let retried = filed(&logs, RETRYING, &never);
    let opened = filed(&logs, "circuit breaker changed state", &never);
    assert_eq!(retried.len(), 1, "{retried:?}");
    assert_eq!(opened, retried, "one failure, said the same in both");
    assert!(
        retried[0].starts_with("error sending request: "),
        "reqwest's sentence, then its causes: {retried:?}"
    );
}

/// A head judged a failure and sent again is told as the retry its line
/// files: the attempt, the wait and the status by its code alone, naming no
/// method.
#[tokio::test]
async fn a_head_judged_a_failure_and_sent_again_is_told_as_the_retry_its_line_files() {
    let peer = answering([PeerAnswer::status(503)]).await;
    let (_app, policy) = policy(retrying()).await;
    let logs = LogCapture::install();
    let mut events = policy.events();

    let answered = client(policy)
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("answered");
    assert_eq!(answered.status(), StatusCode::OK, "the resend answered");

    let told = told(&mut events);
    let [
        ResilienceEvent::Retry {
            host: None,
            method: None,
            attempt,
            wait,
            error,
            ..
        },
    ] = &told[..]
    else {
        panic!("one retry, of no decorated method: {told:?}");
    };
    assert_eq!(
        (*attempt, error.as_deref()),
        (1, Some("the dependency answered 503"))
    );
    let line = logs.expect_one(TARGET, RETRYING);
    assert_eq!(
        (
            line.field("host"),
            line.field("method"),
            line.field("attempt"),
            line.field("wait_ms"),
            line.field("error"),
        ),
        (
            None,
            None,
            Some(attempt.to_string()),
            Some(wait.as_nanos().div_ceil(1_000_000).to_string()),
            error.clone(),
        ),
        "the line's milliseconds are the wait's, rounded up"
    );
}

/// A layer of the client's own failing before any answer, its sentence quoting
/// the URL the request was sent to as a client's error does: a middleware
/// after the policy's.
struct Unrouted;

#[derive(Debug, thiserror::Error)]
#[error("no route to {0}")]
struct NoRoute(reqwest::Url);

#[async_trait::async_trait]
impl reqwest_middleware::Middleware for Unrouted {
    async fn handle(
        &self,
        req: reqwest::Request,
        _extensions: &mut http::Extensions,
        _next: reqwest_middleware::Next<'_>,
    ) -> reqwest_middleware::Result<reqwest::Response> {
        Err(reqwest_middleware::Error::middleware(NoRoute(
            req.url().clone(),
        )))
    }
}

/// A retry's event says what its attempt failed on as its line does: the
/// failure's chain, a URL in it cut to its origin, the path and the query,
/// which hold what the caller sent, gone.
#[tokio::test(start_paused = true)]
async fn a_retrys_event_says_its_failures_chain_with_no_url_past_its_origin() {
    const SENT: &str = "s3cr3t";
    const ORIGIN: &str = "https://127.0.0.1:1";
    let (_app, policy) = policy(ResilienceConfig {
        retries: Some(1),
        ..retrying()
    })
    .await;
    let logs = LogCapture::install();
    let mut events = policy.events();
    let client = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
        .with(ResilienceMiddleware::new(policy))
        .with(Unrouted)
        .build();

    let failed = client
        .get(format!("{ORIGIN}/parcels/{SENT}?token={SENT}"))
        .send()
        .await
        .expect_err("no route");
    assert!(
        failed.to_string().contains(SENT),
        "the caller is handed the layer's own error, as it said it: {failed}"
    );

    let told = told(&mut events);
    let [
        ResilienceEvent::Retry {
            error: Some(error), ..
        },
    ] = &told[..]
    else {
        panic!("one retry, saying its error: {told:?}");
    };
    assert_eq!(*error, format!("no route to {ORIGIN}"));
    assert_eq!(
        filed(&logs, RETRYING, &[SENT, "/parcels"]),
        [error.as_str()],
        "said the same in its line"
    );
}

/// An app's error naming reqwest's as its source behind the pointer that
/// shares it, reqwest's error being no `Clone`: the link it hands out is the
/// pointer, which `std` displays as reqwest's whole sentence.
#[derive(Debug, thiserror::Error)]
#[error("the carrier failed")]
struct Shared(#[source] Arc<reqwest::Error>);

/// An app's error holding the I/O error a reader over a body's stream makes
/// of reqwest's, which displays it whole too.
#[derive(Debug, thiserror::Error)]
#[error("the download failed")]
struct Unread(#[from] std::io::Error);

/// What a run tells of two attempts each failing with what `attempt` makes:
/// the `error` of its retry's line, of the opening of the breaker the second
/// failure opens, and of its retry's event, none of which quotes `never`.
async fn told_of_two_failures<E, Fut>(attempt: impl Fn() -> Fut, never: &[&str]) -> [Vec<String>; 3]
where
    E: std::error::Error + 'static,
    Fut: Future<Output = E>,
{
    let (_app, policy) = policy(ResilienceConfig {
        retries: Some(1),
        breaker_window: Some(2),
        breaker_failures: 2,
        ..retrying()
    })
    .await;
    let logs = LogCapture::install();
    let mut events = policy.events();

    let failed = policy
        .run_idempotent(|| async { Err::<(), _>(attempt().await) })
        .await
        .expect_err("each attempt fails");
    assert!(matches!(failed, ResilienceError::Failed(_)), "{failed:?}");

    let retried = told(&mut events)
        .into_iter()
        .filter_map(|event| match event {
            ResilienceEvent::Retry { error, .. } => error,
            _ => None,
        })
        .collect();
    [
        filed(&logs, RETRYING, never),
        filed(&logs, "circuit breaker changed state", never),
        retried,
    ]
}

/// A reqwest error an app's error holds behind a pointer, or inside an I/O
/// error, is told as one it names bare: by its kind and what its causes'
/// types tell, never the URL's path, nor the names rustls quotes of the
/// certificate it refuses, in the retry's line, its event and the breaker's
/// opening.
#[tokio::test]
async fn a_reqwest_error_held_behind_a_pointer_is_told_without_its_url_or_a_certificates_names() {
    const SENT: &str = "s3cr3t";
    const CAUSE: &str =
        "error sending request: invalid peer certificate: certificate not valid for name";
    let other = AUTHORITY.server(&["ledger.internal"]);
    let peer = HttpsPeer::answering(&other, [PeerAnswer::status(200)]).await;
    let url = peer.url(&format!("/parcels/{SENT}?token={SENT}"));
    let authority =
        reqwest::Certificate::from_pem(AUTHORITY.pem().as_bytes()).expect("the authority");
    let http = reqwest::Client::builder()
        .tls_certs_only([authority])
        .build()
        .expect("a client");
    let refused = || async { http.get(&url).send().await.expect_err("another name's") };
    let own = Shared(Arc::new(refused().await)).to_string();
    let handed_out = std::error::Error::source(&Shared(Arc::new(refused().await)))
        .map(ToString::to_string)
        .unwrap_or_default();
    assert!(
        !own.contains(SENT) && handed_out.contains(SENT),
        "the link is the pointer, displaying reqwest's own sentence: {handed_out}"
    );
    let never = [SENT, "/parcels", "for url", "ledger.internal", "DnsName"];

    let shared = told_of_two_failures(|| async { Shared(Arc::new(refused().await)) }, &never).await;
    let said = format!("the carrier failed: {CAUSE}");
    assert_eq!(shared, [vec![said.clone()], vec![said.clone()], vec![said]]);

    let read = told_of_two_failures(
        || async { Unread(std::io::Error::other(refused().await)) },
        &never,
    )
    .await;
    let said = format!("the download failed: {CAUSE}");
    assert_eq!(read, [vec![said.clone()], vec![said.clone()], vec![said]]);
}

/// What an answer's head starts, its body ends: a peer answering `200` and
/// stalling mid-body holds the caller as one that never answered would, so the
/// response the middleware hands back keeps the attempt's bound, the breaker's
/// verdict and the run's slot of the bulkhead until its body ends.
#[tokio::test]
async fn an_answers_body_is_read_within_its_attempts_timeout_and_counts_in_the_breaker() {
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        timeout: Duration::from_millis(200),
        breaker_window: Some(1),
        breaker_failures: 1,
        ..quiet()
    })
    .await;

    let answered = client(Arc::clone(&policy))
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    assert_eq!(answered.status(), StatusCode::OK);
    let read = clock.elapse(answered.bytes()).await;
    assert!(
        read.is_err(),
        "the body's read ends at the attempt's timeout: {read:?}"
    );
    assert!(
        matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "a body cut at its bound is a failure the breaker counts: {:?}",
        policy.breaker_state()
    );
}

/// A dependency answering a head at once and never the rest of its body, as a
/// middleware after the policy's.
struct HeadAlone;

#[async_trait::async_trait]
impl reqwest_middleware::Middleware for HeadAlone {
    async fn handle(
        &self,
        _req: reqwest::Request,
        _extensions: &mut http::Extensions,
        _next: reqwest_middleware::Next<'_>,
    ) -> reqwest_middleware::Result<reqwest::Response> {
        let never = nest_rs_http::futures_util::stream::pending::<
            Result<nest_rs_http::Bytes, std::io::Error>,
        >();
        let body = reqwest::Body::wrap(nest_rs_http::Body::from_stream(never));
        Ok(http::Response::new(body).into())
    }
}

/// The wait for a rate's token is no part of the attempt: a request that
/// waited for its token is handed its whole timeout, counted from its send, to
/// read its body in.
#[tokio::test(start_paused = true)]
async fn a_wait_for_a_token_is_no_part_of_the_timeout_a_body_is_read_within() {
    const BOUND: Duration = Duration::from_millis(100);
    let (_app, policy) = policy(ResilienceConfig {
        timeout: BOUND,
        rate_limit: Some(1),
        rate_window: BOUND,
        rate_wait: Some(BOUND),
        ..quiet()
    })
    .await;
    let client = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
        .with(ResilienceMiddleware::new(policy))
        .with(HeadAlone)
        .build();
    let send = || client.post(format!("https://127.0.0.1:1{PARCEL}")).send();
    drop(send().await.expect("the bucket's one token"));

    let arrived = tokio::time::Instant::now();
    let answered = send().await.expect("its token came within the rate's wait");
    assert_eq!(arrived.elapsed(), BOUND, "sent as its token came");
    let read = answered.bytes().await;
    assert!(
        matches!(
            read.as_ref().map_err(cut),
            Err(Some(ResilienceError::Refused { refusal: ResilienceRefusal::TimedOut { timeout, .. }, .. })) if *timeout == BOUND
        ),
        "the rest never came: {read:?}"
    );
    assert_eq!(
        arrived.elapsed(),
        2 * BOUND,
        "given up its whole timeout after its send"
    );
}

/// The slot's call is read as running for as long as the body holds it.
#[tokio::test]
async fn an_answers_body_holds_its_runs_slot_until_it_is_read_or_dropped() {
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        ..quiet()
    })
    .await;
    let client = client(Arc::clone(&policy));

    let unread = client
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    assert_eq!(
        policy.concurrency_running(),
        Some(1),
        "the call runs while its answer's body is unread"
    );
    let refused = client
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect_err("the one slot is the unread body's");
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Full,
                ..
            }
        ),
        "{refused:?}"
    );
    assert_eq!(peer.requests().len(), 1, "refused unsent");

    drop(unread);
    assert_eq!(
        policy.concurrency_running(),
        Some(0),
        "dropped unread, its call is counted out"
    );
    let next = client
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the slot is free once the answer is dropped");
    assert_eq!(next.status(), StatusCode::OK);
}

/// The policy's refusal the read of a body ended on, when it did: what tells
/// the policy's cut from a transport's failure.
fn cut(error: &reqwest::Error) -> Option<&ResilienceError<Infallible>> {
    nest_rs_core::__private::find_in_chain(error)
}

/// What a caller read off reqwest's response before, it reads still — the URL
/// and the body's length, which reqwest's own conversions lose or derive, the
/// status, the version, the headers, the peer's address, the status as an
/// error — and a body read to its end frees the run's slot there, its call
/// read as running until then and no longer, the response still held.
#[tokio::test]
async fn an_answer_with_a_body_is_reqwests_own_response_and_frees_its_slot_at_the_bodys_end() {
    const BODY: &str = "a parcel on its way";
    let peer = answering([PeerAnswer::body(200, BODY), PeerAnswer::body(404, BODY)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        ..quiet()
    })
    .await;
    let client = client(Arc::clone(&policy));
    let length = u64::try_from(BODY.len()).ok();

    let mut answered = client.get(peer.url(PARCEL)).send().await.expect("answered");
    assert_eq!(policy.concurrency_running(), Some(1), "its body unread");
    assert_eq!(answered.url().as_str(), peer.url(PARCEL));
    assert_eq!(answered.content_length(), length);
    assert_eq!(answered.status(), StatusCode::OK);
    assert_eq!(answered.version(), reqwest::Version::HTTP_11);
    assert_eq!(
        answered
            .headers()
            .get("content-length")
            .map(|length| length.as_bytes()),
        Some(BODY.len().to_string().as_bytes())
    );
    assert_eq!(
        answered.remote_addr().map(|peer| peer.port()),
        Some(peer.port())
    );
    let mut read = Vec::new();
    while let Some(chunk) = answered.chunk().await.expect("a chunk") {
        read.extend_from_slice(&chunk);
    }
    assert_eq!(read, BODY.as_bytes());
    assert_eq!(
        policy.concurrency_running(),
        Some(0),
        "read to its end, its call is counted out"
    );

    let missing = client
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("the slot is free once the body ended");
    drop(answered);
    let refused = missing
        .error_for_status()
        .expect_err("a status that is an error");
    assert_eq!(refused.status(), Some(StatusCode::NOT_FOUND));
    assert_eq!(
        refused.url().map(reqwest::Url::as_str),
        Some(peer.url(PARCEL).as_str())
    );
}

/// The body is streamed, never buffered: its first part is read while the
/// peer still holds the second back, which comes once the peer is released.
/// A body buffered would be read only once it is whole, so the first read
/// would wait for a part the test has not released yet, until the attempt's
/// bound gave it up.
#[tokio::test]
async fn an_answers_body_is_read_as_it_comes_never_buffered() {
    const FIRST: &str = "the first part, ";
    const SECOND: &str = "then the second";
    let peer = answering([PeerAnswer::parted(200, FIRST, SECOND)]).await;
    let (_app, policy) = policy(quiet()).await;

    let mut answered = client(policy)
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    assert_eq!(
        answered.content_length(),
        u64::try_from(FIRST.len() + SECOND.len()).ok()
    );
    let mut read = Vec::new();
    while read.len() < FIRST.len() {
        let chunk = answered.chunk().await.expect("a chunk");
        read.extend_from_slice(&chunk.expect("the first part, the second held back"));
    }
    assert_eq!(read, FIRST.as_bytes());

    peer.release();
    let rest = answered.text().await.expect("the rest");
    assert_eq!(rest, SECOND);
}

/// The timeout the body tests below read under, which each of them outlasts
/// on purpose before it reads or drops.
const BODY_TIMEOUT: Duration = Duration::from_millis(300);

/// A policy of [`BODY_TIMEOUT`] whose breaker one failure opens.
fn opening_on_one_failure() -> ResilienceConfig {
    ResilienceConfig {
        timeout: BODY_TIMEOUT,
        breaker_window: Some(1),
        breaker_failures: 1,
        ..quiet()
    }
}

/// The bound is the dependency's, never its caller's: a caller that takes
/// longer than the timeout between two reads, then waits for a part still on
/// its way — as every read does once a transport's buffers are drained — is
/// handed that part, and the breaker counts nothing.
#[tokio::test]
async fn a_caller_slower_than_the_dependency_is_handed_a_part_that_comes_past_the_bounds_instant() {
    const FIRST: &str = "the first part, ";
    const SECOND: &str = "then the second";
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::parted(200, FIRST, SECOND)]).await;
    let (_app, policy) = policy(opening_on_one_failure()).await;

    let mut answered = client(Arc::clone(&policy))
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    let mut read = Vec::new();
    while read.len() < FIRST.len() {
        let chunk = answered.chunk().await.expect("a chunk");
        read.extend_from_slice(&chunk.expect("the first part"));
    }
    clock
        .advance(BODY_TIMEOUT + Duration::from_millis(50))
        .await;

    peer.release();
    let rest = answered.text().await.expect("the part the read waited for");
    assert_eq!(rest, SECOND);
    assert_eq!(policy.breaker_state(), Some(BreakerState::Closed));
}

/// A read its caller abandons, the response dropped past the bound: the
/// answer is judged by what the transport holds at the drop, so a part the
/// dependency delivered meanwhile, which no read was there to take, counts as
/// the head did.
#[tokio::test]
async fn a_read_abandoned_then_dropped_past_the_bound_counts_what_the_dependency_delivered() {
    const FIRST: &str = "the first part, ";
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::parted(200, FIRST, "then the second")]).await;
    let (_app, policy) = policy(opening_on_one_failure()).await;

    let mut answered = client(Arc::clone(&policy))
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    let mut read = 0;
    while read < FIRST.len() {
        let chunk = answered.chunk().await.expect("a chunk");
        read += chunk.expect("the first part").len();
    }
    let abandoned = tokio::time::timeout(Duration::from_millis(10), answered.chunk());
    let abandoned = clock.elapse(abandoned).await;
    assert!(abandoned.is_err(), "the second part is held back");

    peer.release();
    clock.pass(BODY_TIMEOUT + Duration::from_millis(50)).await;
    drop(answered);
    assert_eq!(policy.breaker_state(), Some(BreakerState::Closed));
}

/// A response dropped while a read of it has waited past the bound for a part
/// the dependency still holds back is a timeout in the breaker, whose opening
/// says so; and no caller is left to answer, so the policy refuses none: its
/// subscriptions are told the breaker's opening alone, no timeout.
#[tokio::test]
async fn a_response_dropped_with_a_read_waiting_past_the_bound_is_a_timeout_told_to_no_caller() {
    const FIRST: &str = "the first part, ";
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::parted(200, FIRST, "then the second")]).await;
    let (_app, policy) = policy(opening_on_one_failure()).await;
    let logs = LogCapture::install();
    let mut events = policy.events();

    let mut answered = client(Arc::clone(&policy))
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    let mut read = 0;
    while read < FIRST.len() {
        let chunk = answered.chunk().await.expect("a chunk");
        read += chunk.expect("the first part").len();
    }
    let abandoned = tokio::time::timeout(Duration::from_millis(10), answered.chunk());
    let abandoned = clock.elapse(abandoned).await;
    assert!(abandoned.is_err(), "the second part is held back");
    clock
        .advance(BODY_TIMEOUT + Duration::from_millis(50))
        .await;
    assert_eq!(
        policy.breaker_state(),
        Some(BreakerState::Closed),
        "an abandoned read is given up by no timer: nothing is counted until the drop"
    );
    drop(answered);

    assert!(
        matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "the part never came within the bound"
    );
    let opening = logs.expect_one(TARGET, "circuit breaker changed state");
    assert_eq!(
        opening.field("error").as_deref(),
        Some("the call did not answer within its timeout"),
        "{opening:?}"
    );
    let told = told(&mut events);
    assert!(
        matches!(
            &told[..],
            [ResilienceEvent::Transition {
                from: BreakerPhase::Closed,
                to: BreakerPhase::Open,
                manual: false,
                ..
            }]
        ),
        "the opening alone, and no timeout: {told:?}"
    );
}

/// A body the policy gives up at the attempt's bound reaches the caller as
/// reqwest's own error, the policy's refusal in its chain with the `503` every
/// edge answers, and frees the run's slot as it is given up, the response
/// still held.
#[tokio::test]
async fn a_body_given_up_at_its_bound_answers_reqwests_error_holding_the_policys_refusal() {
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        timeout: Duration::from_millis(200),
        concurrency: Some(1),
        ..quiet()
    })
    .await;
    let client = client(policy);

    let mut answered = client
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    let declared = answered.content_length();
    let half = answered.chunk().await.expect("read").expect("what came");
    assert_eq!(
        u64::try_from(2 * half.len()).ok(),
        declared,
        "the half the peer wrote before it stalled"
    );
    let given_up = clock
        .elapse(answered.chunk())
        .await
        .expect_err("the rest never came");

    assert!(given_up.is_decode(), "reqwest's own error: {given_up:?}");
    assert!(
        matches!(
            cut(&given_up),
            Some(ResilienceError::Refused { refusal: ResilienceRefusal::TimedOut { timeout, .. }, .. }) if *timeout == Duration::from_millis(200)
        ),
        "{given_up:?}"
    );
    let problem = nest_rs_core::__private::find_in_chain::<Problem>(&given_up)
        .expect("the problem rides the chain");
    assert_eq!((problem.status(), problem.code()), (503, code::UNAVAILABLE));

    let next = client
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the slot is free once the body is given up");
    assert_eq!(next.status(), StatusCode::OK);
    drop(answered);
}

/// A body given up at its bound is told as the timeout it is, once, saying
/// the attempt's bound and no method, after the opening of the breaker it
/// counted in; the head that answered before it told nothing.
#[tokio::test]
async fn a_body_given_up_at_its_bound_is_told_as_a_timeout_once() {
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        timeout: Duration::from_millis(200),
        breaker_window: Some(1),
        breaker_failures: 1,
        ..quiet()
    })
    .await;
    let mut events = policy.events();

    let answered = client(policy)
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    assert_eq!(told(&mut events), [], "an answer's head tells nothing");
    let read = clock.elapse(answered.bytes()).await;
    assert!(
        read.is_err(),
        "the body's read ends at the attempt's timeout: {read:?}"
    );

    let told = told(&mut events);
    assert!(
        matches!(
            &told[..],
            [
                ResilienceEvent::Transition {
                    from: BreakerPhase::Closed,
                    to: BreakerPhase::Open,
                    manual: false,
                    ..
                },
                ResilienceEvent::Timeout { host: None, method: None, timeout, .. },
            ] if *timeout == Duration::from_millis(200)
        ),
        "{told:?}"
    );
}

/// What a line says of a body the policy gave up: reqwest's kinds, then the
/// policy's own sentence and the `503` it answers, constants of the framework.
const BODY_GIVEN_UP: &str = "error decoding response body: request or response body error: the \
                             call did not answer within its timeout: 503 UNAVAILABLE";

/// A body the policy gives up says so wherever its error is said: the line an
/// edge files for it reads the policy's timeout, never a body that did not
/// decode with its cause left out.
#[tokio::test]
async fn a_body_the_policy_gave_up_says_so_on_a_line() {
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        timeout: Duration::from_millis(200),
        ..quiet()
    })
    .await;

    let answered = client(policy)
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answers");
    let given_up = clock.elapse(answered.bytes()).await.expect_err("given up");

    assert_eq!(nest_rs_core::error_message(&given_up), BODY_GIVEN_UP);
    assert_eq!(
        nest_rs_core::error_message(&CarrierFailed::Unread(given_up)),
        format!("the carrier's answer could not be read: {BODY_GIVEN_UP}")
    );
}

/// A tracker's API, under a policy of its own.
#[instance]
struct Tracker;

/// A bulkhead, so a run meets the breaker as it opens, before any attempt.
#[module(imports = [ResilienceModule::for_root((Tracker, ResilienceConfig {
    timeout: Duration::from_millis(200),
    breaker_window: Some(2),
    breaker_failures: 2,
    concurrency: Some(1),
    ..quiet()
}))])]
struct TrackerModule;

/// Each refusal of a named instance's middleware names that instance wherever
/// its chain is said: a body given up at the timeout, a head given up there,
/// and the request the breaker those two failures opened refuses as its run
/// opens, unsent.
#[tokio::test]
async fn a_named_instances_middleware_names_it_in_each_refusal() {
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200), PeerAnswer::Silent]).await;
    let app = HeadlessApp::builder()
        .module::<TrackerModule>()
        .build_headless()
        .await
        .expect("a named instance's policy boots");
    let client = client(held::<Tracker>(&app));
    let sent = || client.get(peer.url(PARCEL)).send();

    let answered = sent().await.expect("the head answers");
    let cut = clock.elapse(answered.bytes()).await;
    let cut = cut.expect_err("the body is given up");
    let unanswered = clock.elapse_once(|| peer.requests().len() == 2, sent());
    let unanswered = unanswered.await.expect_err("the head is given up");
    let refused = sent().await.expect_err("the breaker opened on both");

    let named = "the call did not answer within the timeout of the instance `tracker`: 503 \
                 UNAVAILABLE";
    assert_eq!(
        [&cut as &dyn std::error::Error, &unanswered, &refused].map(nest_rs_core::error_message),
        [
            format!("error decoding response body: request or response body error: {named}"),
            named.to_owned(),
            "the circuit breaker of the instance `tracker` is open: 503 UNAVAILABLE".to_owned(),
        ]
    );
    assert_eq!(
        peer.requests().len(),
        2,
        "the refused request is never sent"
    );
}

/// The policy a decorated method reading a body under the client's own runs
/// under.
#[instance]
struct Reading;

/// What a call to the carrier fails with, naming the client's error as its
/// source.
#[derive(Debug, thiserror::Error)]
enum CarrierFailed {
    #[error("the carrier did not answer")]
    Unanswered(#[from] reqwest_middleware::Error),
    #[error("the carrier's answer could not be read")]
    Unread(#[from] reqwest::Error),
}

/// A host the test builds itself: the policy its method runs under, and a
/// client under a policy of its own.
struct Carrier {
    reading: Arc<ResiliencePolicy<Reading>>,
    http: ClientWithMiddleware,
    parcel: String,
    /// Whether the head of its answer came.
    answered: AtomicBool,
}

impl Carrier {
    #[resilient(reading, idempotent)]
    async fn parcel(&self) -> Result<String, ResilienceError<CarrierFailed>> {
        let answered = self.http.get(&self.parcel).send().await?;
        self.answered.store(true, Ordering::Relaxed);
        Ok(answered.text().await?)
    }
}

#[module(imports = [
    ResilienceModule::for_root(ResilienceConfig {
        timeout: Duration::from_millis(200),
        ..quiet()
    }),
    ResilienceModule::for_root((Reading, ResilienceConfig {
        retries: Some(1),
        backoff_first: Duration::from_millis(1),
        backoff_ceiling: Duration::from_millis(2),
        breaker_window: Some(1),
        breaker_failures: 1,
        ..ResilienceConfig::default()
    })),
])]
struct ReadingModule;

/// A decorated method reading a body the client's policy gives up tells that
/// timeout as what its attempt failed on: in the line of the retry it earns,
/// in that retry's event and in the opening of its own breaker.
#[tokio::test]
async fn a_body_the_clients_policy_gave_up_is_told_as_its_timeout_by_the_method_reading_it() {
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let app = HeadlessApp::builder()
        .module::<ReadingModule>()
        .build_headless()
        .await
        .expect("both policies boot");
    let carrier = Carrier {
        reading: held::<Reading>(&app),
        http: client(held::<nest_rs_core::Unnamed>(&app)),
        parcel: peer.url(PARCEL),
        answered: AtomicBool::new(false),
    };
    let logs = LogCapture::install();
    let mut events = carrier.reading.events();

    let answered = || carrier.answered.load(Ordering::Relaxed);
    let refused = clock.elapse_once(answered, carrier.parcel());
    let refused = refused.await.expect_err("its breaker opened");
    assert!(
        matches!(
            refused,
            ResilienceError::Refused {
                refusal: ResilienceRefusal::Open { .. },
                ..
            }
        ),
        "{refused:?}"
    );

    let said = format!("the carrier's answer could not be read: {BODY_GIVEN_UP}");
    let never = [PARCEL, "127.0.0.1"];
    assert_eq!(filed(&logs, RETRYING, &never), [said.as_str()]);
    assert_eq!(
        filed(&logs, "circuit breaker changed state", &never),
        [said.as_str()]
    );
    let told = told(&mut events);
    assert!(
        matches!(
            &told[..],
            [
                ResilienceEvent::Transition { .. },
                ResilienceEvent::Retry {
                    method: Some("parcel"),
                    error: Some(error),
                    ..
                },
                ResilienceEvent::Refusal { .. },
            ] if *error == said
        ),
        "{told:?}"
    );
}

/// A host whose decorated method sends through a client under the very policy
/// it runs under.
struct Courier {
    upstream: Arc<ResiliencePolicy>,
    http: ClientWithMiddleware,
    parcel: String,
}

impl Courier {
    #[resilient(upstream)]
    async fn parcel(&self) -> Result<String, ResilienceError<CarrierFailed>> {
        let answered = self.http.get(&self.parcel).send().await?;
        Ok(answered.text().await?)
    }
}

/// A request sent inside an attempt of its own client's policy — by a run of
/// that policy or a method decorated with it — shares that attempt's slot and
/// turn: its body is read whole under them, no second slot is taken, and each
/// attempt counts once, its request's outcome in it.
#[tokio::test]
async fn a_request_sent_inside_an_attempt_of_its_own_policy_is_counted_once_by_that_attempt() {
    const BODY: &str = "a parcel on its way";
    let peer = answering([PeerAnswer::body(200, BODY), PeerAnswer::body(200, BODY)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        breaker_window: Some(4),
        breaker_failures: 1,
        ..quiet()
    })
    .await;
    let http = client(Arc::clone(&policy));
    let url = peer.url(PARCEL);

    let ran = policy
        .run(|| async {
            let answered = http.get(&url).send().await?;
            Ok::<_, CarrierFailed>(answered.text().await?)
        })
        .await
        .expect("the body read inside the run's attempt");
    let courier = Courier {
        upstream: Arc::clone(&policy),
        http,
        parcel: url,
    };
    let decorated = courier
        .parcel()
        .await
        .expect("the body read inside the method's attempt");

    assert_eq!([ran.as_str(), decorated.as_str()], [BODY, BODY]);
    assert_eq!(peer.requests().len(), 2, "each sent once");
    assert_eq!(policy.concurrency_running(), Some(0), "every slot freed");
    let stats = policy.breaker_stats().expect("the policy has a breaker");
    assert_eq!(
        (stats.outcomes, stats.failures),
        (2, 0),
        "each attempt counted once, a success"
    );
}

/// A host whose decorated method sends two requests at once through a client
/// under the very policy it runs under, its error the call's `ReqwestError`.
struct Pair {
    upstream: Arc<ResiliencePolicy>,
    http: ClientWithMiddleware,
    parcel: String,
}

impl Pair {
    #[resilient(upstream)]
    async fn both(&self) -> Result<u16, ResilienceError<nest_rs_reqwest::ReqwestError>> {
        let (first, second) = tokio::join!(
            self.http.get(&self.parcel).send(),
            self.http.get(&self.parcel).send(),
        );
        let (first, second) = (first?, second?);
        Ok(first.status().as_u16() + second.status().as_u16())
    }
}

/// A request its own policy refuses unsent inside an attempt of that policy —
/// the attempt's one slot already shared with a request, under a bulkhead
/// with no wait — passed on as the method's `ReqwestError`, sent its
/// dependency nothing: the attempt counts nowhere.
#[tokio::test]
async fn a_request_its_own_policy_refuses_inside_its_attempt_passed_on_counts_nowhere() {
    let peer = answering([PeerAnswer::body(200, "a parcel")]).await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        breaker_window: Some(4),
        breaker_failures: 1,
        ..quiet()
    })
    .await;
    let pair = Pair {
        upstream: Arc::clone(&policy),
        http: client(Arc::clone(&policy)),
        parcel: peer.url(PARCEL),
    };
    let refused = pair.both().await;
    assert!(
        matches!(&refused, Err(ResilienceError::Failed(failed)) if failed.status().is_none()),
        "the second request refused unsent: {refused:?}"
    );
    assert_eq!(peer.requests().len(), 1, "one sent");
    let stats = policy.breaker_stats().expect("the policy has a breaker");
    assert_eq!((stats.outcomes, stats.failures), (0, 0), "counted nowhere");
    assert_eq!(policy.concurrency_running(), Some(0), "every slot freed");
}

/// An idempotent request sent inside an attempt its policy never sends again
/// — a run once — is sent again as the middleware's retries say: nothing
/// around it multiplies them. Answered on its retry, it fails no attempt:
/// the run once counts once, a success, and a breaker of one failure stays
/// closed.
#[tokio::test]
async fn a_request_sent_inside_an_attempt_never_sent_again_is_sent_again() {
    let peer = answering([PeerAnswer::status(503)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        breaker_window: Some(1),
        breaker_failures: 1,
        ..retrying()
    })
    .await;
    let http = client(Arc::clone(&policy));
    let url = peer.url(PARCEL);

    let answered = policy
        .run(|| async { Ok::<_, CarrierFailed>(http.get(&url).send().await?.status()) })
        .await
        .expect("answered");

    assert_eq!(answered, StatusCode::OK, "the request sent again answered");
    assert_eq!(peer.requests().len(), 2, "sent again once");
    let stats = policy.breaker_stats().expect("the policy has a breaker");
    assert_eq!(
        (stats.outcomes, stats.failures),
        (1, 0),
        "the run once counted once, a success: the request answered"
    );
    assert_eq!(policy.breaker_state(), Some(BreakerState::Closed));
}

/// A middleware below the policy's fetching a credential through that very
/// policy before each request, the fetch failing once then answering.
struct Credentialing {
    policy: Arc<ResiliencePolicy>,
    fetched: Arc<std::sync::atomic::AtomicU32>,
}

#[async_trait::async_trait]
impl reqwest_middleware::Middleware for Credentialing {
    async fn handle(
        &self,
        req: reqwest::Request,
        extensions: &mut http::Extensions,
        next: reqwest_middleware::Next<'_>,
    ) -> reqwest_middleware::Result<reqwest::Response> {
        self.fetched.store(0, Ordering::Relaxed);
        let fetched = &self.fetched;
        let _credential = self
            .policy
            .run_idempotent(|| async {
                if fetched.fetch_add(1, Ordering::Relaxed) == 0 {
                    Err(std::io::Error::other("the credential store is down"))
                } else {
                    Ok("credential")
                }
            })
            .await;
        next.run(req, extensions).await
    }
}

/// A call of the policy made inside a request's attempt — a middleware
/// below the policy's calling it — keeps its retries when the request is
/// never sent again, a `POST`, as inside any attempt never sent again: the
/// fetch is sent twice. Inside a `GET` the middleware may send again, it is
/// sent once.
#[tokio::test]
async fn a_call_made_inside_a_request_never_sent_again_keeps_its_retries() {
    for (method, fetches) in [(reqwest::Method::POST, 2), (reqwest::Method::GET, 1)] {
        let peer = answering([]).await;
        let (_app, policy) = policy(retrying()).await;
        let fetched = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let authority =
            reqwest::Certificate::from_pem(AUTHORITY.pem().as_bytes()).expect("the authority");
        let http = reqwest_middleware::ClientBuilder::new(
            reqwest::Client::builder()
                .tls_certs_only([authority])
                .build()
                .expect("a client"),
        )
        .with(ResilienceMiddleware::new(Arc::clone(&policy)))
        .with(Credentialing {
            policy: Arc::clone(&policy),
            fetched: Arc::clone(&fetched),
        })
        .with(ReqwestMiddleware::new())
        .build();

        let answered = http
            .request(method.clone(), peer.url(PARCEL))
            .send()
            .await
            .expect("answered");

        assert_eq!(answered.status(), StatusCode::OK, "{method}");
        assert_eq!(fetched.load(Ordering::Relaxed), fetches, "{method}");
    }
}

/// A nested request's body gives the attempt's slot back as it ends: two
/// parcels read whole one after the other inside one attempt under a
/// bulkhead of one both answer, the second on the slot the first gave back.
#[tokio::test]
async fn a_body_read_inside_an_attempt_of_its_own_policy_gives_its_slot_back_as_it_ends() {
    const BODY: &str = "a parcel on its way";
    let peer = answering([PeerAnswer::body(200, BODY), PeerAnswer::body(200, BODY)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        ..quiet()
    })
    .await;
    let http = client(Arc::clone(&policy));
    let url = peer.url(PARCEL);

    let read = policy
        .run(|| async {
            let first = http.get(&url).send().await?.text().await?;
            let second = http.get(&url).send().await?.text().await?;
            Ok::<_, CarrierFailed>([first, second])
        })
        .await
        .expect("both bodies read on the attempt's slot");

    assert_eq!(read, [BODY, BODY]);
    assert_eq!(peer.requests().len(), 2, "each sent once");
    assert_eq!(policy.concurrency_running(), Some(0), "every slot freed");
}

/// A nested request's body held unread keeps the slot it shares with its
/// attempt: under a bulkhead of one, a second request of the policy sent
/// while the first body is still held is refused unsent.
#[tokio::test]
async fn a_body_held_unread_inside_an_attempt_of_its_own_policy_keeps_its_slot() {
    const BODY: &str = "a parcel on its way";
    let peer = answering([PeerAnswer::body(200, BODY), PeerAnswer::body(200, BODY)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        ..quiet()
    })
    .await;
    let http = client(Arc::clone(&policy));
    let url = peer.url(PARCEL);

    let second = policy
        .run(|| async {
            let first = http.get(&url).send().await?;
            let second = http.get(&url).send().await.map(|answer| answer.status());
            drop(first);
            Ok::<_, CarrierFailed>(second.map_err(|error| error.to_string()))
        })
        .await
        .expect("the attempt answers");

    assert!(second.is_err(), "{second:?}");
    assert_eq!(
        peer.requests().len(),
        1,
        "the second request refused unsent"
    );
    assert_eq!(policy.concurrency_running(), Some(0), "every slot freed");
}

/// A nested request's body that fails fails the attempt it was read in,
/// though the attempt swallows the error and answers `Ok`: a breaker of one
/// failure opens.
#[tokio::test]
async fn a_body_cut_short_inside_an_attempt_of_its_own_policy_fails_that_attempt() {
    let peer = answering([PeerAnswer::truncated(200)]).await;
    let (_app, policy) = policy(opening()).await;
    let http = client(Arc::clone(&policy));
    let url = peer.url(PARCEL);

    let swallowed = policy
        .run(|| async {
            let answered = http.get(&url).send().await?;
            let cut = answered.bytes().await.is_err();
            Ok::<_, CarrierFailed>(cut)
        })
        .await;

    assert!(matches!(swallowed, Ok(true)), "{swallowed:?}");
    assert!(
        matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "the body's failure failed the attempt: {:?}",
        policy.breaker_state()
    );
}

/// A response handed out of the attempt its request was sent in is read
/// past that attempt, which has answered: its body holds nothing of the
/// policy, no slot while it is read and no turn its failure counts in, so a
/// body cut short leaves a breaker of one failure closed. Named on the
/// failures page as the limit of a nested call.
#[tokio::test]
async fn a_body_read_after_its_attempt_answered_holds_nothing_of_the_policy() {
    let peer = answering([PeerAnswer::truncated(200)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        breaker_window: Some(1),
        breaker_failures: 1,
        ..quiet()
    })
    .await;
    let http = client(Arc::clone(&policy));
    let url = peer.url(PARCEL);

    let handed_out = policy
        .run(|| async { Ok::<_, CarrierFailed>(http.get(&url).send().await?) })
        .await
        .expect("the head answered inside the attempt");
    assert_eq!(
        policy.concurrency_running(),
        Some(0),
        "no slot held past the attempt"
    );
    assert!(handed_out.bytes().await.is_err(), "the body was cut short");

    assert_eq!(policy.breaker_state(), Some(BreakerState::Closed));
    let stats = policy.breaker_stats().expect("the policy has a breaker");
    assert_eq!(
        (stats.outcomes, stats.failures),
        (1, 0),
        "the attempt alone"
    );
}

/// What the indicator below asks the carrier for, and whether its check got
/// as far as reading the answer's body.
struct Watched {
    parcel: String,
    reading: AtomicBool,
}

#[injectable]
struct CarrierIndicator {
    #[inject]
    upstream: Arc<ResiliencePolicy>,
    #[inject]
    watched: Arc<Watched>,
}

#[indicators]
impl CarrierIndicator {
    /// A request sent under the policy, a few milliseconds of the check's own
    /// once its head answered, then its body read whole.
    #[readiness]
    async fn carrier_answers(&self) -> Result<(), CarrierFailed> {
        let http = client(Arc::clone(&self.upstream));
        let answered = http.get(&self.watched.parcel).send().await?;
        tokio::time::advance(Duration::from_millis(5)).await;
        self.watched.reading.store(true, Ordering::Relaxed);
        answered.bytes().await?;
        Ok(())
    }
}

/// How long the health edge below lets a check run: well inside the policy's
/// timeout.
const CHECK: Duration = Duration::from_millis(300);

#[module(
    imports = [
        HealthModule::for_root(HealthConfig {
            indicator_timeout: CHECK,
            ..HealthConfig::default()
        }),
        ResilienceModule::for_root(ResilienceConfig {
            breaker_window: Some(1),
            breaker_failures: 1,
            ..quiet()
        }),
    ],
    providers = [CarrierIndicator],
)]
struct CarrierHealthModule;

/// The health edge cutting an indicator drops the response its check reads
/// inside the deadline it cut at: a read waiting there for a body that never
/// ends is a timeout in the breaker of the policy the request was sent under,
/// whatever the check took of its own between the head and the body, and
/// however much of the policy's timeout is left.
#[tokio::test]
async fn a_body_its_indicator_reads_as_the_health_edge_cuts_it_has_timed_out() {
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let app = HeadlessApp::builder()
        .module::<CarrierHealthModule>()
        .provide(Watched {
            parcel: peer.url(PARCEL),
            reading: AtomicBool::new(false),
        })
        .build_headless()
        .await
        .expect("an indicator over a client under the policy boots");
    let health = app.container().get::<HealthService>().expect("provided");
    let watched = app.container().get::<Watched>().expect("seeded");
    let policy = held::<nest_rs_core::Unnamed>(&app);
    let logs = LogCapture::install();

    let started = tokio::time::Instant::now();
    let probed = health.probe(ProbeKind::Readiness);
    let probed = clock.elapse_once(|| watched.reading.load(Ordering::Relaxed), probed);
    let probed = probed.await;

    assert_eq!(probed.status, IndicatorStatus::Down);
    assert!(
        started.elapsed() < quiet().timeout / 2,
        "cut by the health edge, the policy's timeout far from spent"
    );
    assert!(
        watched.reading.load(Ordering::Relaxed),
        "the cut found the check reading its answer's body"
    );
    assert_eq!(peer.requests().len(), 1);
    assert!(
        matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "{:?}",
        policy.breaker_state()
    );
    let opening = logs.expect_one(TARGET, "circuit breaker changed state");
    assert_eq!(
        opening.field("error").as_deref(),
        Some("the call did not answer within its timeout"),
        "{opening:?}"
    );
}

/// A body the dependency cuts short is a transport failure, never the
/// policy's refusal: it reaches the caller as reqwest's error, and counts in
/// the breaker, whose opening says its chain without the URL it was read from.
#[tokio::test]
async fn a_body_cut_short_by_the_dependency_is_a_failure_told_as_its_chain() {
    let peer = answering([PeerAnswer::truncated(200)]).await;
    let (_app, policy) = policy(opening()).await;
    let logs = LogCapture::install();

    let answered = client(Arc::clone(&policy))
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    assert_eq!(policy.breaker_state(), Some(BreakerState::Closed));
    let failed = answered.bytes().await.expect_err("half a body");

    assert!(failed.is_decode(), "reqwest's own error: {failed:?}");
    assert!(
        cut(&failed).is_none(),
        "no refusal of the policy's: {failed:?}"
    );
    assert!(
        matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "{:?}",
        policy.breaker_state()
    );
    let opened = filed(
        &logs,
        "circuit breaker changed state",
        &[PARCEL, "127.0.0.1"],
    );
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert!(
        opened[0].starts_with("request or response body error: "),
        "reqwest's sentence, then its causes: {opened:?}"
    );
}

/// A body the dependency cuts short is no attempt the policy gave up: the
/// failure is told by the opening of the breaker it counts in, and no timeout.
#[tokio::test]
async fn a_body_cut_short_by_the_dependency_is_told_by_the_breakers_opening_alone() {
    let peer = answering([PeerAnswer::truncated(200)]).await;
    let (_app, policy) = policy(opening()).await;
    let mut events = policy.events();

    let answered = client(policy)
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    let failed = answered.bytes().await.expect_err("half a body");
    assert!(cut(&failed).is_none(), "the transport's own: {failed:?}");

    let told = told(&mut events);
    assert!(
        matches!(
            &told[..],
            [ResilienceEvent::Transition {
                from: BreakerPhase::Closed,
                to: BreakerPhase::Open,
                manual: false,
                ..
            }]
        ),
        "{told:?}"
    );
}

/// A request answered while a retry is left is covered as one sent once is:
/// its head is handed back before its body, which holds the run's slot while
/// unread, is given up at the attempt's bound, and counts in the breaker.
#[tokio::test]
async fn the_body_of_a_request_answered_with_a_retry_left_is_read_under_the_policy_never_buffered()
{
    let clock = StillClock::hold();
    let peer = answering([PeerAnswer::stalling(200)]).await;
    let (_app, policy) = policy(ResilienceConfig {
        timeout: BODY_TIMEOUT,
        concurrency: Some(1),
        breaker_window: Some(1),
        breaker_failures: 1,
        ..retrying()
    })
    .await;

    // Guards against a hang alone: a body buffered before its head is handed
    // back never comes whole.
    let sent = client(Arc::clone(&policy)).get(peer.url(PARCEL)).send();
    let answered = tokio::time::timeout(Duration::from_secs(3), sent)
        .await
        .expect("the head is handed back before its body")
        .expect("the head answered");
    assert_eq!(peer.requests().len(), 1, "at its first attempt");
    assert_eq!(
        policy.concurrency_running(),
        Some(1),
        "the call runs while its answer's body is unread"
    );

    let given_up = clock
        .elapse(answered.bytes())
        .await
        .expect_err("the rest never came");
    assert!(
        matches!(
            cut(&given_up),
            Some(ResilienceError::Refused { refusal: ResilienceRefusal::TimedOut { timeout, .. }, .. }) if *timeout == BODY_TIMEOUT
        ),
        "{given_up:?}"
    );
    assert!(
        matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "{:?}",
        policy.breaker_state()
    );
    assert_eq!(policy.concurrency_running(), Some(0));
}

/// A probe follows the body's rules: answered with no body, it closes the
/// breaker as its head comes; answered with one, it keeps the probe's turn
/// while the body is unread, and closes the breaker when the caller, having
/// read the status alone, drops the response. A request refused beside the
/// response held is told the probe's whole bound, the policy's timeout, where
/// one refused beside a probe still unanswered is told what is left of it:
/// nothing counts a held answer down.
#[tokio::test]
async fn a_probes_answer_closes_the_breaker_once_its_body_is_read_or_dropped() {
    let peer = answering([PeerAnswer::status(200), PeerAnswer::stalling(200)]).await;
    let config = ResilienceConfig {
        breaker_window: Some(1),
        breaker_failures: 1,
        ..quiet()
    };
    let timeout = config.timeout;
    let (_app, policy) = policy(config).await;
    let client = client(Arc::clone(&policy));
    let probing = || async {
        policy
            .open_breaker(Duration::from_millis(1))
            .expect("a breaker");
        nest_rs_testing::wait_until(Duration::from_secs(10), || {
            policy.breaker_state() == Some(BreakerState::HalfOpen)
        })
        .await;
    };

    probing().await;
    let bodiless = client.get(peer.url(PARCEL)).send().await.expect("answered");
    assert_eq!(policy.breaker_state(), Some(BreakerState::Closed));
    drop(bodiless);

    probing().await;
    let unread = client
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect("the head answered");
    assert_eq!(unread.status(), StatusCode::OK);
    let refused = client
        .get(peer.url(PARCEL))
        .send()
        .await
        .expect_err("the unread body holds the probe's turn");
    assert!(
        matches!(
            refusal(&refused),
            ResilienceError::Refused { refusal: ResilienceRefusal::Open { retry_after, .. }, .. } if *retry_after == timeout
        ),
        "{refused:?}"
    );
    drop(unread);
    assert_eq!(policy.breaker_state(), Some(BreakerState::Closed));
}

/// What is returned is the last attempt's answer: one the run sends again is
/// dropped unread, its slot kept by the run, and a last answer counted as a
/// failure at its head is still the caller's to read.
#[tokio::test]
async fn an_answer_sent_again_is_dropped_and_the_last_is_the_callers_to_read() {
    let peer = answering([
        PeerAnswer::body(503, "down"),
        PeerAnswer::body(200, "up"),
        PeerAnswer::body(503, "down again"),
    ])
    .await;
    let (_app, policy) = policy(ResilienceConfig {
        concurrency: Some(1),
        breaker_window: Some(3),
        breaker_failures: 2,
        ..retrying()
    })
    .await;
    let client = client(Arc::clone(&policy));

    let answered = client.get(peer.url(PARCEL)).send().await.expect("answered");
    assert_eq!(answered.status(), StatusCode::OK);
    assert_eq!(answered.text().await.expect("the last answer's body"), "up");
    assert_eq!(peer.requests().len(), 2);

    let failed = client
        .post(peer.url(PARCEL))
        .send()
        .await
        .expect("the slot is free, and a POST is sent once");
    assert_eq!(failed.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        matches!(policy.breaker_state(), Some(BreakerState::Open { .. })),
        "the window's second 503 counted at its head, its body unread"
    );
    assert_eq!(failed.text().await.expect("its body"), "down again");
}
