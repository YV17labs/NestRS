//! Covers `src/class.rs` through the decorator: a method writing no key reads
//! the class its `Err` carries — a status a retry does not cure counted
//! nowhere, sent once and answered as it is, one of the six it may cure a
//! failure sent again, an `Err` saying nothing a failure — through its own
//! `ToProblem`, read by every run its keys choose, a `Problem` in its chain, or
//! a reqwest error's status; a key written decides its axis alone, either way;
//! a fallback left unfiltered answers all but the dependency's own answer; the
//! wait a `ReqwestError` kept is waited as the middleware waits it; a refusal
//! of the policy on the method's client is no failure of its own; a header
//! refused, by reqwest or by the method itself, counts nowhere and is left to
//! its caller, whatever its error says above it; and a call run by hand, generic over its
//! error, reads its chain alone.

use std::convert::Infallible;
use std::result::Result as Outcome;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use nest_rs_core::{Problem, ToProblem, code};
use nest_rs_reqwest::ReqwestError;
use nest_rs_resilience::{
    BreakerState, ResilienceConfig, ResilienceError, ResilienceMiddleware, ResiliencePolicy,
    ResilienceRefusal, resilient,
};
use nest_rs_testing::HeadlessApp;

/// An answer of `status` to a request, as reqwest hands it back, asking
/// `retry_after` when given one: no request is sent, the class being read off
/// what the answer says.
fn answer(status: u16, retry_after: Option<&str>) -> reqwest::Response {
    let mut answer = http::Response::builder().status(status);
    if let Some(asked) = retry_after {
        answer = answer.header(reqwest::header::RETRY_AFTER, asked);
    }
    answer.body("the page").expect("an answer").into()
}

/// What the parcel service answers in error, saying its class through its own
/// `ToProblem` alone.
#[derive(Clone, Copy, Debug, thiserror::Error)]
enum NoParcel {
    #[error("the parcel service knows no such parcel")]
    Unknown,
    #[error("the parcel service is overloaded")]
    Overloaded,
}

impl ToProblem for NoParcel {
    fn to_problem(&self) -> Option<Problem> {
        Some(match self {
            Self::Unknown => Problem::new(404, code::NOT_FOUND),
            Self::Overloaded => Problem::new(503, code::UNAVAILABLE),
        })
    }
}

/// What looking a parcel up failed on, which `?` converts into the
/// `NoParcel` a method's fallback names.
#[derive(Debug)]
struct LookedUp(NoParcel);

impl From<LookedUp> for NoParcel {
    fn from(looked_up: LookedUp) -> Self {
        looked_up.0
    }
}

/// The client every request a test builds comes from: one, its TLS set up once.
static CLIENT: std::sync::LazyLock<reqwest::Client> =
    std::sync::LazyLock::new(reqwest::Client::new);

/// A request whose header carries a client's `tenant`, which reqwest may refuse.
fn for_tenant(tenant: &str) -> reqwest::Result<reqwest::Request> {
    CLIENT
        .get("https://upstream.example/")
        .header("x-tenant", tenant)
        .build()
}

/// A client's `tenant` as the header value the method converts it to itself,
/// which `http` may refuse.
fn converted(tenant: &str) -> Result<String, NoHeader> {
    let tenant = reqwest::header::HeaderValue::from_str(tenant)?;
    Ok(tenant.to_str().unwrap_or_default().to_owned())
}

/// An error saying nothing of itself.
#[derive(Debug, thiserror::Error)]
#[error("the upstream failed")]
struct Mute;

/// What a tenant's page failed on: the app's own error, answering its client
/// the status it was made with, whatever it holds.
#[derive(Debug, thiserror::Error)]
#[error("the tenant's page failed")]
struct BadTenant(u16, #[source] ReqwestError);

impl ToProblem for BadTenant {
    fn to_problem(&self) -> Option<Problem> {
        Some(Problem::new(self.0, code::UNAVAILABLE))
    }
}

/// What a tenant's page failed on where the method converts the header itself.
#[derive(Debug, thiserror::Error)]
#[error("the tenant names no header")]
struct NoHeader(#[from] reqwest::header::InvalidHeaderValue);

/// [`Pages::parcel`]'s answer under a name of the app's own.
type Parcel = Result<String, ResilienceError<NoParcel>>;

/// [`Pages::parcel`]'s answer under a generic name of the app's own.
type Looked<T> = Result<T, ResilienceError<NoParcel>>;

/// A host the test builds itself: methods under its `upstream` policy.
struct Pages {
    upstream: Arc<ResiliencePolicy>,
    /// How many attempts its methods made.
    sent: AtomicU32,
    /// How many times its fallback answered.
    fell_back: AtomicU32,
}

impl Pages {
    fn sending(&self) {
        self.sent.fetch_add(1, Ordering::Relaxed);
    }

    /// The docs' first example: reqwest's status error into a
    /// `ReqwestError`, no key.
    #[resilient(upstream, idempotent)]
    async fn page(&self, status: u16) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(answer(status, None).error_for_status()?.text().await?)
    }

    /// [`page`](Self::page), the answer's status read by `ReqwestError`, which
    /// keeps the wait it asks.
    #[resilient(upstream, idempotent)]
    async fn waited(&self, status: u16) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(ReqwestError::for_status(answer(status, Some("3")))?
            .text()
            .await?)
    }

    #[resilient(upstream, idempotent)]
    async fn mute(&self) -> Result<String, ResilienceError<Mute>> {
        self.sending();
        Err(Mute)
    }

    #[resilient(upstream, idempotent)]
    async fn parcel(&self, failed: NoParcel) -> Result<String, ResilienceError<NoParcel>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its retries written to take no `Err`, its
    /// breaker left to the class.
    #[resilient(upstream, idempotent, retry_if = |_| false)]
    async fn parcel_never_resent(
        &self,
        failed: NoParcel,
    ) -> Result<String, ResilienceError<NoParcel>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its breaker written to count every `Err`, its
    /// retries left to the class.
    #[resilient(upstream, idempotent, record_if = |_| true)]
    async fn parcel_always_recorded(
        &self,
        failed: NoParcel,
    ) -> Result<String, ResilienceError<NoParcel>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its answer named by an alias.
    #[resilient(upstream, idempotent)]
    async fn parcel_aliased(&self, failed: NoParcel) -> Parcel {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its answer named by a generic alias.
    #[resilient(upstream, idempotent)]
    async fn parcel_looked_up(&self, failed: NoParcel) -> Looked<String> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its `Result` renamed.
    #[resilient(upstream, idempotent)]
    async fn parcel_renamed(&self, failed: NoParcel) -> Outcome<String, ResilienceError<NoParcel>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its error an `impl Error` the body fixes.
    #[resilient(upstream, idempotent)]
    async fn parcel_inferred(
        &self,
        failed: NoParcel,
    ) -> Result<String, ResilienceError<impl std::error::Error + use<>>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its error an `impl Error` the body's `?`
    /// leaves open, fixed by the error its fallback takes.
    #[resilient(upstream, idempotent, fallback = parcel_cached)]
    async fn parcel_named_by_its_fallback(
        &self,
        failed: NoParcel,
    ) -> Result<String, ResilienceError<impl std::error::Error + use<>>> {
        self.sending();
        let looked_up: Result<String, LookedUp> = Err(LookedUp(failed));
        Ok(looked_up?)
    }

    async fn parcel_cached(
        &self,
        _failed: NoParcel,
        _error: ResilienceError<NoParcel>,
    ) -> Result<String, ResilienceError<NoParcel>> {
        self.fell_back.fetch_add(1, Ordering::Relaxed);
        Ok("the cached parcel".to_owned())
    }

    /// [`parcel`](Self::parcel), run once: no retry to send it again.
    #[resilient(upstream)]
    async fn parcel_once(&self, failed: NoParcel) -> Result<String, ResilienceError<NoParcel>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel_once`](Self::parcel_once), its run handing it a cancellation
    /// token.
    #[resilient(upstream, cancel = token)]
    async fn parcel_cancellable(
        &self,
        failed: NoParcel,
    ) -> Result<String, ResilienceError<NoParcel>> {
        self.sending();
        if token.is_cancelled() {
            return Ok("cancelled".to_owned());
        }
        Err(failed)
    }

    /// [`parcel`](Self::parcel), its run handing it a cancellation token.
    #[resilient(upstream, idempotent, cancel = token)]
    async fn parcel_again_cancellable(
        &self,
        failed: NoParcel,
    ) -> Result<String, ResilienceError<NoParcel>> {
        self.sending();
        if token.is_cancelled() {
            return Ok("cancelled".to_owned());
        }
        Err(failed)
    }

    /// [`parcel`](Self::parcel), under a fallback its `fallback_if` takes for
    /// every error, its retries and its breaker reading the class.
    #[resilient(upstream, idempotent, fallback = parcel_cached, fallback_if = |_| true)]
    async fn parcel_filtered(&self, failed: NoParcel) -> Result<String, ResilienceError<NoParcel>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), generic over its error, bounded by
    /// `ToProblem`.
    #[resilient(upstream, idempotent)]
    async fn parcel_of<E: std::error::Error + ToProblem + Copy + 'static>(
        &self,
        failed: E,
    ) -> Result<String, ResilienceError<E>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel`](Self::parcel), generic over its error, bounded by no
    /// `ToProblem`.
    #[resilient(upstream, idempotent)]
    async fn parcel_of_any<E: std::error::Error + Copy + 'static>(
        &self,
        failed: E,
    ) -> Result<String, ResilienceError<E>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel_of`](Self::parcel_of), under a fallback generic over the error
    /// it is handed.
    #[resilient(upstream, idempotent, fallback = parcel_cached_of)]
    async fn parcel_of_or_cached<E: std::error::Error + ToProblem + Copy + 'static>(
        &self,
        failed: E,
    ) -> Result<String, ResilienceError<E>> {
        self.sending();
        Err(failed)
    }

    /// [`parcel_of_any`](Self::parcel_of_any), under the same fallback.
    #[resilient(upstream, idempotent, fallback = parcel_cached_of)]
    async fn parcel_of_any_or_cached<E: std::error::Error + Copy + 'static>(
        &self,
        failed: E,
    ) -> Result<String, ResilienceError<E>> {
        self.sending();
        Err(failed)
    }

    async fn parcel_cached_of<E: std::error::Error + 'static>(
        &self,
        _failed: E,
        _error: ResilienceError<E>,
    ) -> Result<String, ResilienceError<E>> {
        self.fell_back.fetch_add(1, Ordering::Relaxed);
        Ok("the cached parcel".to_owned())
    }

    /// [`page`](Self::page), its keys taking every `Err` for a failure to send
    /// again.
    #[resilient(upstream, idempotent, retry_if = |_| true, record_if = |_| true)]
    async fn page_every_err(&self, status: u16) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(answer(status, None).error_for_status()?.text().await?)
    }

    /// A request whose header carries a client's input, which reqwest may
    /// refuse.
    #[resilient(upstream, idempotent)]
    async fn page_for(&self, tenant: &str) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(for_tenant(tenant)?.url().to_string())
    }

    /// [`page_for`](Self::page_for), its error the app's own, answering its
    /// client `status`, under a fallback left unfiltered.
    #[resilient(upstream, idempotent, fallback = tenant_cached)]
    async fn tenant_page(
        &self,
        tenant: &str,
        status: u16,
    ) -> Result<String, ResilienceError<BadTenant>> {
        self.sending();
        let built = for_tenant(tenant).map_err(|refused| BadTenant(status, refused.into()))?;
        Ok(built.url().to_string())
    }

    async fn tenant_cached(
        &self,
        _tenant: &str,
        _status: u16,
        _error: ResilienceError<BadTenant>,
    ) -> Result<String, ResilienceError<BadTenant>> {
        self.fell_back.fetch_add(1, Ordering::Relaxed);
        Ok("the cached page".to_owned())
    }

    /// [`page_for`](Self::page_for) under a fallback left unfiltered.
    #[resilient(upstream, idempotent, fallback = cached_for)]
    async fn page_for_or_cached(
        &self,
        tenant: &str,
    ) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(for_tenant(tenant)?.url().to_string())
    }

    /// [`page_for_or_cached`](Self::page_for_or_cached), its `fallback_if`
    /// taking every error.
    #[resilient(upstream, idempotent, fallback = cached_for, fallback_if = |_| true)]
    async fn page_for_or_cached_always(
        &self,
        tenant: &str,
    ) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(for_tenant(tenant)?.url().to_string())
    }

    async fn cached_for(
        &self,
        _tenant: &str,
        _error: ResilienceError<ReqwestError>,
    ) -> Result<String, ResilienceError<ReqwestError>> {
        self.fell_back.fetch_add(1, Ordering::Relaxed);
        Ok("the cached page".to_owned())
    }

    /// [`page_for`](Self::page_for), the method converting the header itself.
    #[resilient(upstream, idempotent)]
    async fn page_for_converted(&self, tenant: &str) -> Result<String, ResilienceError<NoHeader>> {
        self.sending();
        converted(tenant)
    }

    /// [`page_for_converted`](Self::page_for_converted) under a fallback left
    /// unfiltered.
    #[resilient(upstream, idempotent, fallback = cached_converted)]
    async fn page_for_converted_or_cached(
        &self,
        tenant: &str,
    ) -> Result<String, ResilienceError<NoHeader>> {
        self.sending();
        converted(tenant)
    }

    async fn cached_converted(
        &self,
        _tenant: &str,
        _error: ResilienceError<NoHeader>,
    ) -> Result<String, ResilienceError<NoHeader>> {
        self.fell_back.fetch_add(1, Ordering::Relaxed);
        Ok("the cached page".to_owned())
    }

    /// [`page`](Self::page), its keys taking no `Err` for one.
    #[resilient(upstream, idempotent, retry_if = |_| false, record_if = |_| false)]
    async fn page_no_err(&self, status: u16) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(answer(status, None).error_for_status()?.text().await?)
    }

    #[resilient(upstream, fallback = cached)]
    async fn page_or_cached(&self, status: u16) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(answer(status, None).error_for_status()?.text().await?)
    }

    #[resilient(upstream, fallback = cached, fallback_if = |_| true)]
    async fn page_or_cached_always(
        &self,
        status: u16,
    ) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        Ok(answer(status, None).error_for_status()?.text().await?)
    }

    async fn cached(
        &self,
        _status: u16,
        _error: ResilienceError<ReqwestError>,
    ) -> Result<String, ResilienceError<ReqwestError>> {
        self.fell_back.fetch_add(1, Ordering::Relaxed);
        Ok("the cached page".to_owned())
    }

    /// A page asked of a client under another policy's middleware.
    #[resilient(upstream, idempotent)]
    async fn relayed(
        &self,
        client: &reqwest_middleware::ClientWithMiddleware,
    ) -> Result<String, ResilienceError<ReqwestError>> {
        self.sending();
        let answered = client.get("https://upstream.example/").send().await?;
        Ok(ReqwestError::for_status(answered)?.text().await?)
    }

    fn sent(&self) -> u32 {
        self.sent.swap(0, Ordering::Relaxed)
    }

    fn counted(&self) -> (usize, usize) {
        let stats = self.upstream.breaker_stats().expect("a breaker");
        (stats.outcomes, stats.failures)
    }
}

/// A client a [`Courier`] calls, the error its methods answer named by it.
trait Carrier {
    type Error: std::error::Error + Copy + Send + Sync + 'static;

    fn failed(&self) -> Self::Error;
}

/// A [`Carrier`] failing with what it was handed.
struct Failing(NoParcel);

impl Carrier for Failing {
    type Error = NoParcel;

    fn failed(&self) -> NoParcel {
        self.0
    }
}

/// A host generic over its carrier: its methods' error is the carrier's, a
/// projection the decorator sees as such.
struct Courier<C> {
    upstream: Arc<ResiliencePolicy>,
    carrier: C,
    sent: AtomicU32,
}

impl<C: Carrier + Send + Sync> Courier<C> {
    /// The carrier's error, bounded by `std::error::Error` alone.
    #[resilient(upstream, idempotent)]
    async fn fetch(&self) -> Result<String, ResilienceError<C::Error>> {
        self.sent.fetch_add(1, Ordering::Relaxed);
        Err(self.carrier.failed())
    }

    fn sent(&self) -> u32 {
        self.sent.swap(0, Ordering::Relaxed)
    }

    fn counted(&self) -> (usize, usize) {
        let stats = self.upstream.breaker_stats().expect("a breaker");
        (stats.outcomes, stats.failures)
    }
}

impl<C: Carrier + Send + Sync> Courier<C>
where
    C::Error: ToProblem,
{
    /// The carrier's error, bounded by `ToProblem` too.
    #[resilient(upstream, idempotent)]
    async fn fetch_said(&self) -> Result<String, ResilienceError<C::Error>> {
        self.sent.fetch_add(1, Ordering::Relaxed);
        Err(self.carrier.failed())
    }
}

/// A [`Courier`] over a carrier failing with `failed`, under the default
/// breaker and retries.
async fn couriered(failed: NoParcel) -> (HeadlessApp, Courier<Failing>) {
    let (app, upstream) = crate::policy(ResilienceConfig {
        backoff_first: Duration::from_millis(100),
        ..ResilienceConfig::default()
    })
    .await;
    let courier = Courier {
        upstream,
        carrier: Failing(failed),
        sent: AtomicU32::new(0),
    };
    (app, courier)
}

/// A [`Pages`] under the default breaker and retries, the first retry after
/// about 100 ms and a `Retry-After` honoured up to 5 s.
async fn hosted() -> (HeadlessApp, Pages) {
    let (app, upstream) = crate::policy(ResilienceConfig {
        backoff_first: Duration::from_millis(100),
        backoff_ceiling: Duration::from_secs(5),
        ..ResilienceConfig::default()
    })
    .await;
    let pages = Pages {
        upstream,
        sent: AtomicU32::new(0),
        fell_back: AtomicU32::new(0),
    };
    (app, pages)
}

/// The finding the default was changed for: every request for a page the
/// upstream does not have was its failure, sent three times, and a handful
/// opened the breaker for every caller. Its `404` is its answer now, sent once
/// and counted nowhere, however many come; written keys take it back.
#[tokio::test(start_paused = true)]
async fn a_burst_of_404s_opens_no_breaker_and_each_is_sent_once() {
    let (_app, pages) = hosted().await;
    for _ in 0..20 {
        let missing = pages.page(404).await;
        assert!(
            matches!(&missing, Err(ResilienceError::Failed(failed))
                if failed.status() == Some(reqwest::StatusCode::NOT_FOUND)),
            "{missing:?}"
        );
    }
    assert_eq!(pages.sent(), 20, "each sent once");
    assert_eq!(pages.upstream.breaker_state(), Some(BreakerState::Closed));
    assert_eq!(pages.counted(), (0, 0), "and counted in neither direction");

    for _ in 0..4 {
        let _ = pages.page_every_err(404).await;
    }
    assert!(
        matches!(
            pages.upstream.breaker_state(),
            Some(BreakerState::Open { .. })
        ),
        "the keys taking every `Err`, the same burst opens it: {:?}",
        pages.upstream.breaker_state()
    );
}

/// Each status a retry may cure is the dependency failing: sent again up to
/// the policy's retries, each attempt a failure.
#[tokio::test(start_paused = true)]
async fn each_status_a_retry_may_cure_is_sent_again_and_counted() {
    for status in [408, 429, 500, 502, 503, 504] {
        let (_app, pages) = hosted().await;
        let failed = pages.page(status).await;
        assert!(
            matches!(&failed, Err(ResilienceError::Failed(failed))
                if failed.status().map(|status| status.as_u16()) == Some(status)),
            "{status}: {failed:?}"
        );
        assert_eq!(pages.sent(), 3, "{status}: sent again twice");
        assert_eq!(pages.counted(), (3, 3), "{status}: each attempt a failure");
    }
}

/// No class is no pass: an `Err` saying nothing of itself stays its
/// dependency failing.
#[tokio::test(start_paused = true)]
async fn an_err_saying_nothing_stays_a_failure_sent_again() {
    let (_app, pages) = hosted().await;
    assert!(matches!(
        pages.mute().await,
        Err(ResilienceError::Failed(Mute))
    ));
    assert_eq!(pages.sent(), 3);
    assert_eq!(pages.counted(), (3, 3));
}

/// A domain error says its class through its own `ToProblem`, which the
/// decorator reads where the method's type tells it: no `Problem` need ride
/// its chain.
#[tokio::test(start_paused = true)]
async fn a_domain_error_says_its_class_through_its_own_to_problem() {
    let (_app, pages) = hosted().await;
    assert!(matches!(
        pages.parcel(NoParcel::Unknown).await,
        Err(ResilienceError::Failed(NoParcel::Unknown))
    ));
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)));
    assert!(matches!(
        pages.parcel(NoParcel::Overloaded).await,
        Err(ResilienceError::Failed(NoParcel::Overloaded))
    ));
    assert_eq!((pages.sent(), pages.counted()), (3, (3, 3)));
}

/// What a method's error says of itself through its own `ToProblem` is read
/// however its type is named: an alias of its answer, plain or generic, or a
/// `Result` renamed, as the type written out; inferred by the body, an `impl
/// Error`; named by the error its fallback takes alone, the body's `?` leaving
/// it open; or a bound of a method generic over it. One generic over an error
/// it bounds by no `ToProblem` reads its chain alone, where that `404` says
/// nothing.
#[tokio::test(start_paused = true)]
async fn an_errors_own_to_problem_is_read_however_its_type_is_named() {
    let (_app, pages) = hosted().await;
    assert!(pages.parcel_aliased(NoParcel::Unknown).await.is_err());
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)), "an alias");

    let (_app, pages) = hosted().await;
    assert!(pages.parcel_looked_up(NoParcel::Unknown).await.is_err());
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "a generic alias"
    );

    let (_app, pages) = hosted().await;
    assert!(pages.parcel_renamed(NoParcel::Unknown).await.is_err());
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "a `Result` renamed"
    );

    let (_app, pages) = hosted().await;
    assert!(pages.parcel_inferred(NoParcel::Unknown).await.is_err());
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)), "inferred");

    let (_app, pages) = hosted().await;
    let answered = pages.parcel_named_by_its_fallback(NoParcel::Unknown).await;
    assert!(
        answered.is_err(),
        "the dependency's answer, no fallback in its place"
    );
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "named by its fallback"
    );
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 0);
    let fell_back = pages
        .parcel_named_by_its_fallback(NoParcel::Overloaded)
        .await;
    assert_eq!(fell_back.ok().as_deref(), Some("the cached parcel"));
    assert_eq!(
        (pages.sent(), pages.counted()),
        (3, (3, 3)),
        "its `503` a failure"
    );
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 1);

    let (_app, pages) = hosted().await;
    assert!(pages.parcel_of(NoParcel::Unknown).await.is_err());
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "bounded by it"
    );

    let (_app, pages) = hosted().await;
    assert!(pages.parcel_of_any(NoParcel::Unknown).await.is_err());
    assert_eq!(
        (pages.sent(), pages.counted()),
        (3, (3, 3)),
        "bounded by none"
    );
}

/// A method generic over its error reads its class under a fallback as with
/// none: its own `ToProblem` where it bounds the error by it, that `404` left
/// to its caller, and its chain alone where it bounds it by none, where that
/// `404` says nothing — a failure, sent again, the fallback answering.
#[tokio::test(start_paused = true)]
async fn a_method_generic_over_its_error_reads_its_class_alike_under_a_fallback() {
    let (_app, pages) = hosted().await;
    assert!(pages.parcel_of_or_cached(NoParcel::Unknown).await.is_err());
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "bounded by it"
    );
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 0);

    let (_app, pages) = hosted().await;
    let answered = pages.parcel_of_any_or_cached(NoParcel::Unknown).await;
    assert_eq!(answered.ok().as_deref(), Some("the cached parcel"));
    assert_eq!(
        (pages.sent(), pages.counted()),
        (3, (3, 3)),
        "bounded by none"
    );
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 1);
}

/// What a method's error says of itself through its own `ToProblem` is read
/// by every run its keys choose — one never sending again, one its caller can
/// cancel, one under a fallback its `fallback_if` filters, whose retries and
/// breaker read the class still: its `404` sent once and counted nowhere, its
/// `503` a failure.
#[tokio::test(start_paused = true)]
async fn an_errors_own_to_problem_is_read_by_every_run_its_keys_choose() {
    let (_app, pages) = hosted().await;
    assert!(pages.parcel_once(NoParcel::Unknown).await.is_err());
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)), "run once");
    assert!(pages.parcel_once(NoParcel::Overloaded).await.is_err());
    assert_eq!((pages.sent(), pages.counted()), (1, (1, 1)), "a failure");

    let (_app, pages) = hosted().await;
    assert!(pages.parcel_cancellable(NoParcel::Unknown).await.is_err());
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)), "cancellable");
    assert!(
        pages
            .parcel_cancellable(NoParcel::Overloaded)
            .await
            .is_err()
    );
    assert_eq!((pages.sent(), pages.counted()), (1, (1, 1)), "a failure");

    let (_app, pages) = hosted().await;
    assert!(
        pages
            .parcel_again_cancellable(NoParcel::Unknown)
            .await
            .is_err()
    );
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "sent again and cancellable"
    );
    assert!(
        pages
            .parcel_again_cancellable(NoParcel::Overloaded)
            .await
            .is_err()
    );
    assert_eq!((pages.sent(), pages.counted()), (3, (3, 3)), "sent again");

    let (_app, pages) = hosted().await;
    let answered = pages.parcel_filtered(NoParcel::Unknown).await;
    assert_eq!(answered.ok().as_deref(), Some("the cached parcel"));
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "its filter takes it, its retries and its breaker do not"
    );
    let answered = pages.parcel_filtered(NoParcel::Overloaded).await;
    assert_eq!(answered.ok().as_deref(), Some("the cached parcel"));
    assert_eq!((pages.sent(), pages.counted()), (3, (3, 3)), "sent again");
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 2);
}

/// A key written decides its axis alone, the class read by none: one taking
/// every `Err` counts and sends again a `404`, one taking none leaves a `503`
/// sent once and counted nowhere.
#[tokio::test(start_paused = true)]
async fn written_keys_decide_their_axis_alone_either_way() {
    let (_app, pages) = hosted().await;
    let _ = pages.page_every_err(404).await;
    assert_eq!((pages.sent(), pages.counted()), (3, (3, 3)));
    let (_app, pages) = hosted().await;
    let _ = pages.page_no_err(503).await;
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)));
}

/// An error named by projection, `<C as Carrier>::Error`, is read as any
/// other: bounded by `ToProblem`, by what it says of itself, a `404` sent once
/// and counted nowhere and a `503` sent again; bounded by `std::error::Error`
/// alone, by its chain, where that `404` says nothing.
#[tokio::test(start_paused = true)]
async fn an_error_named_by_projection_is_read_by_its_bound() {
    let (_app, courier) = couriered(NoParcel::Unknown).await;
    assert!(courier.fetch_said().await.is_err());
    assert_eq!(
        (courier.sent(), courier.counted()),
        (1, (0, 0)),
        "a 404, bounded"
    );
    let (_app, courier) = couriered(NoParcel::Overloaded).await;
    assert!(courier.fetch_said().await.is_err());
    assert_eq!(
        (courier.sent(), courier.counted()),
        (3, (3, 3)),
        "a 503, bounded"
    );
    let (_app, courier) = couriered(NoParcel::Unknown).await;
    assert!(courier.fetch().await.is_err());
    assert_eq!(
        (courier.sent(), courier.counted()),
        (3, (3, 3)),
        "a 404, unbounded"
    );
}

/// One key written decides its axis, and the axis left out reads the class
/// the error says through its own `ToProblem` alone, no `Problem` in its chain:
/// `retry_if` taking no `Err` leaves a `404` counted nowhere and a `503` counted
/// once; `record_if` taking every `Err` leaves a `404` sent once and a `503`
/// sent again.
#[tokio::test(start_paused = true)]
async fn the_axis_a_written_key_leaves_reads_the_errors_own_to_problem() {
    let (_app, pages) = hosted().await;
    assert!(pages.parcel_never_resent(NoParcel::Unknown).await.is_err());
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (0, 0)),
        "a 404, retries written"
    );
    let (_app, pages) = hosted().await;
    assert!(
        pages
            .parcel_never_resent(NoParcel::Overloaded)
            .await
            .is_err()
    );
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (1, 1)),
        "a 503, retries written"
    );

    let (_app, pages) = hosted().await;
    assert!(
        pages
            .parcel_always_recorded(NoParcel::Unknown)
            .await
            .is_err()
    );
    assert_eq!(
        (pages.sent(), pages.counted()),
        (1, (1, 1)),
        "a 404, breaker written"
    );
    let (_app, pages) = hosted().await;
    assert!(
        pages
            .parcel_always_recorded(NoParcel::Overloaded)
            .await
            .is_err()
    );
    assert_eq!(
        (pages.sent(), pages.counted()),
        (3, (3, 3)),
        "a 503, breaker written"
    );
}

/// A request reqwest refused a header of was never built: counted nowhere and
/// not sent again, so a client's input reaching a header opens no breaker
/// however often it is sent.
#[tokio::test(start_paused = true)]
async fn a_header_reqwest_refused_opens_no_breaker() {
    let (_app, pages) = hosted().await;
    for _ in 0..20 {
        assert!(pages.page_for("a\nb").await.is_err());
    }
    assert_eq!(
        (pages.sent(), pages.counted()),
        (20, (0, 0)),
        "each built once"
    );
    assert_eq!(pages.upstream.breaker_state(), Some(BreakerState::Closed));
}

/// A refused header is read before the status its error says above it: an
/// app's error answering `400`, or `502` as it answers every failure of its
/// upstream, is counted nowhere, sent once and left to its caller, whose
/// client is told that status, no fallback answering in its place.
#[tokio::test(start_paused = true)]
async fn a_refused_header_is_read_before_the_status_its_error_says() {
    let (_app, pages) = hosted().await;
    for status in [400, 502] {
        for _ in 0..20 {
            let Err(refused) = pages.tenant_page("a\nb", status).await else {
                panic!("reqwest refused the header");
            };
            let told = refused.to_problem().map(|problem| problem.status());
            assert_eq!(told, Some(status));
        }
        assert_eq!(
            (pages.sent(), pages.counted()),
            (20, (0, 0)),
            "{status}: each built once"
        );
        assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 0, "{status}");
    }
    assert_eq!(pages.upstream.breaker_state(), Some(BreakerState::Closed));
}

/// A fallback left unfiltered answers in place of the dependency failing and
/// leaves its answer to the caller, as it is; `fallback_if` written takes it.
#[tokio::test(start_paused = true)]
async fn a_fallback_left_unfiltered_leaves_the_dependencys_answer_to_its_caller() {
    let (_app, pages) = hosted().await;
    let missing = pages.page_or_cached(404).await;
    assert!(
        matches!(&missing, Err(ResilienceError::Failed(failed))
            if failed.status() == Some(reqwest::StatusCode::NOT_FOUND)),
        "{missing:?}"
    );
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 0);
    let down = pages.page_or_cached(503).await;
    assert_eq!(down.ok().as_deref(), Some("the cached page"));
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 1);
    let taken = pages.page_or_cached_always(404).await;
    assert_eq!(taken.ok().as_deref(), Some("the cached page"));
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 1);
}

/// A request reqwest refused a header of is the call's own to mend: a
/// fallback left unfiltered does not answer in its place, so a credential
/// that builds no header fails every call aloud; `fallback_if` written takes
/// it.
#[tokio::test(start_paused = true)]
async fn a_fallback_left_unfiltered_leaves_a_refused_header_to_its_caller() {
    let (_app, pages) = hosted().await;
    let refused = pages.page_for_or_cached("a\nb").await;
    assert!(
        matches!(&refused, Err(ResilienceError::Failed(failed)) if failed.is_unbuilt()),
        "{refused:?}"
    );
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 0);
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)));
    let taken = pages.page_for_or_cached_always("a\nb").await;
    assert_eq!(taken.ok().as_deref(), Some("the cached page"));
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 1);
}

/// A header the method refuses itself, with `http`, was never built either:
/// counted nowhere and not sent again however often a client sends it, and
/// left to its caller under a fallback left unfiltered.
#[tokio::test(start_paused = true)]
async fn a_header_the_method_refused_itself_opens_no_breaker_and_reaches_its_caller() {
    let (_app, pages) = hosted().await;
    for _ in 0..20 {
        assert!(pages.page_for_converted("a\nb").await.is_err());
    }
    assert_eq!(
        (pages.sent(), pages.counted()),
        (20, (0, 0)),
        "each converted once"
    );
    assert_eq!(pages.upstream.breaker_state(), Some(BreakerState::Closed));
    let refused = pages.page_for_converted_or_cached("a\nb").await;
    assert!(
        matches!(&refused, Err(ResilienceError::Failed(NoHeader(_)))),
        "{refused:?}"
    );
    assert_eq!(pages.fell_back.swap(0, Ordering::Relaxed), 0);
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)));
}

/// `ReqwestError::for_status` keeps the `Retry-After` a `429` asks, which
/// reqwest's own status error drops: the retry waits it whole, as the
/// middleware does, stretched by a fifth at most.
#[tokio::test(start_paused = true)]
async fn the_wait_a_reqwest_error_kept_is_waited_before_the_retry() {
    let (_app, pages) = hosted().await;
    let started = tokio::time::Instant::now();
    let _ = pages.waited(429).await;
    assert_eq!(pages.sent(), 3);
    let waited = started.elapsed();
    let asked = Duration::from_secs(6);
    assert!(
        asked <= waited && waited <= asked + asked / 5,
        "two waits of the 3 s asked: {waited:?}"
    );
}

/// A request its client's own policy refused unsent sent the method's
/// dependency nothing: no failure of the method's policy, not sent again,
/// and its client is answered the `503` and the `Retry-After` of that refusal.
#[tokio::test(start_paused = true)]
async fn a_request_its_clients_policy_refused_unsent_is_no_failure_of_the_methods() {
    let (_app, pages) = hosted().await;
    let (_partner_app, partner) = crate::policy(ResilienceConfig::default()).await;
    partner
        .open_breaker(Duration::from_secs(30))
        .expect("a breaker");
    let client = reqwest_middleware::ClientBuilder::new(reqwest::Client::new())
        .with(ResilienceMiddleware::new(partner))
        .build();
    let refused = pages.relayed(&client).await;
    assert_eq!((pages.sent(), pages.counted()), (1, (0, 0)));
    let Err(refused) = refused else {
        panic!("the partner's breaker refused the request");
    };
    let problem = refused.to_problem().expect("the refusal's problem");
    assert_eq!(
        (problem.status(), problem.code(), problem.retry_after()),
        (503, code::UNAVAILABLE, Some(30))
    );
}

/// A call run by hand is generic over its error, so its class is read off its
/// chain alone — a `Problem`, a reqwest error's status — and an error saying
/// its class only through its own `ToProblem` is a failure there.
#[tokio::test(start_paused = true)]
async fn a_call_run_by_hand_reads_the_class_of_its_errors_chain_alone() {
    #[derive(Debug, thiserror::Error)]
    #[error("the page is gone")]
    struct Gone(#[source] Problem);

    let (_app, pages) = hosted().await;
    let sent = AtomicU32::new(0);
    let gone = pages
        .upstream
        .run_idempotent(|| async {
            sent.fetch_add(1, Ordering::Relaxed);
            Err::<(), _>(Gone(Problem::new(410, code::NOT_FOUND)))
        })
        .await;
    assert!(matches!(gone, Err(ResilienceError::Failed(Gone(_)))));
    assert_eq!(sent.swap(0, Ordering::Relaxed), 1);
    let missing = pages
        .upstream
        .run_idempotent(|| async {
            sent.fetch_add(1, Ordering::Relaxed);
            answer(404, None).error_for_status().map(drop)
        })
        .await;
    assert!(missing.is_err());
    assert_eq!(sent.swap(0, Ordering::Relaxed), 1);
    assert_eq!(pages.counted(), (0, 0));

    let unknown = pages
        .upstream
        .run_idempotent(|| async {
            sent.fetch_add(1, Ordering::Relaxed);
            Err::<(), _>(NoParcel::Unknown)
        })
        .await;
    assert!(matches!(
        unknown,
        Err(ResilienceError::Failed(NoParcel::Unknown))
    ));
    assert_eq!(
        sent.swap(0, Ordering::Relaxed),
        3,
        "its `ToProblem` unread by a run generic over it"
    );
    assert_eq!(pages.counted(), (3, 3));
}

/// A refusal of the policy's own ends its run, as before: no class is read of
/// it, its fallback answers in its place.
#[tokio::test(start_paused = true)]
async fn the_policys_own_refusal_is_answered_by_its_fallback() {
    let (_app, pages) = hosted().await;
    pages
        .upstream
        .open_breaker(Duration::from_secs(30))
        .expect("a breaker");
    let answered = pages.page_or_cached(404).await;
    assert_eq!(answered.ok().as_deref(), Some("the cached page"));
    assert_eq!(pages.sent(), 0, "refused unsent");
    let refused: Result<(), ResilienceError<Infallible>> =
        pages.upstream.run(|| async { Ok(()) }).await;
    assert!(matches!(
        refused,
        Err(ResilienceError::Refused {
            refusal: ResilienceRefusal::Open { .. },
            ..
        })
    ));
}
