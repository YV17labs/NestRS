//! Resilience for nestrs: a named policy runs every call to a dependency an app
//! does not control — a payment provider, a carrier's API, a language model —
//! so a slow one holds no request past its timeout and a down one is not
//! hammered by every retry.
//!
//! Import [`ResilienceModule<I>`](ResilienceModule) in the module whose
//! provider injects `Arc<ResiliencePolicy<I>>`, for an instance marker
//! `#[instance] struct I` naming the dependency
//! (`<PREFIX>_RESILIENCE__<INSTANCE>__*`, [`ResilienceConfig`]), and decorate
//! the method making the call: [`#[resilient(field)]`](macro@resilient) runs
//! its body once, `#[resilient(field, idempotent)]` again after a timeout or a
//! failing `Err`, up to its retries. A call that is not a whole method runs
//! through [`ResiliencePolicy::run`] or [`ResiliencePolicy::run_idempotent`].
//! An attempt makes a [`CancellationToken`] only for a call that reads it: a
//! decorated method names it in its body with the `cancel` key, and a closure
//! takes it through [`ResiliencePolicy::run_cancellable`] or
//! [`ResiliencePolicy::run_idempotent_cancellable`]. Every attempt is bounded
//! by the policy's timeout and the unit's deadline, whichever ends first — and,
//! made from an attempt of another policy, by that one's — and counted in its
//! circuit breaker; the bulkhead bounds how many run at once and how many wait
//! for a slot, and the rate limit how many attempts are sent per window, a
//! retry included. An `Err` a call answers is read by the class it carries,
//! nearest first — the problem its error says of itself, where a decorated
//! method's type tells it, then a [`Problem`](nest_rs_core::Problem) in its
//! chain, then, under the `reqwest` feature, a reqwest error's status, no
//! status and no problem beneath a failure of the client's middlewares but a
//! policy's refusal: one of the six statuses a retry may cure — `408`, `429`,
//! `500`, `502`, `503`, `504` — or a status RFC 9110 has a client read as a
//! server's error — a `5xx` no registry names, as its class's `500`, and one
//! past `599` — is its dependency failing, counted in the breaker and sent
//! again when the call is idempotent, and so is an `Err` saying no class at
//! all; any other status is the dependency's answer, counted in neither
//! direction, sent once and answered as it is; a refusal unsent of another
//! policy that error carries sent the dependency nothing, counted nowhere and
//! sent once; and so is a request reqwest refused a header of, never built and
//! read before any status, which no fallback answers for either. A method's
//! keys say otherwise, each on its own axis: `retry_if` says which `Err` is
//! sent again and `retry_ok_if` which `Ok`, and `record_if` which `Err` is a
//! failure in the breaker, one it refuses counting there as neither a failure
//! nor a success; and `fallback` names the method answering in place of the
//! error a run ends on — the call's own, or the policy's refusal —
//! `fallback_if` saying which, and with it left out every error but the
//! dependency's answer, a request never built and an unsettled savepoint. A
//! refusal — a timeout, an open breaker, a full bulkhead, a reached rate limit
//! — is a [`ResilienceError`] every edge answers `503`, an open breaker's and a
//! reached rate limit's with the `Retry-After` each knows. A breaker's state is
//! read through [`ResiliencePolicy::breaker_state`], and switched by hand
//! through [`ResiliencePolicy::open_breaker`] and
//! [`ResiliencePolicy::close_breaker`]. Under the `reqwest` feature,
//! [`ResilienceMiddleware`] runs the app's own reqwest client under a policy.
//!
//! **A policy tells what it does three ways, each with facts of its own.** A
//! line on [`TARGET`], for an operator. At `debug`: a retry, once it is
//! certain; a retry given up, the dependency asking a wait past the backoff's
//! ceiling or the unit's deadline leaving it no time; an attempt's savepoint
//! the database could not settle; a wait for a token of the rate; a call the
//! bulkhead or the rate refuses; and a fallback answering. At `warn`: a
//! breaker's transition.
//! A call an open breaker refuses, a call its unit had no time left to send
//! and a run ending on a timeout file no line of their own: the breaker said
//! it opened once, and each caller is answered its refusal. An event in code: [`ResiliencePolicy::events`] opens a
//! subscription to each retry, attempt given up at its bound, call refused
//! unsent, transition and fallback as a [`ResilienceEvent`]; a wait, a retry
//! given up and an unsettled savepoint are lines alone. And what it holds
//! now, read through
//! [`breaker_state`](ResiliencePolicy::breaker_state),
//! [`breaker_stats`](ResiliencePolicy::breaker_stats),
//! [`concurrency_running`](ResiliencePolicy::concurrency_running),
//! [`concurrency_waiting`](ResiliencePolicy::concurrency_waiting) and
//! [`rate_available`](ResiliencePolicy::rate_available).
//!
//! Under the `opentelemetry` feature a policy counts on the global meter, by
//! its instance, each transition of its breaker, each call it sent again,
//! each run it ended on its own refusal and each fallback answering, and its
//! reads are observed there. The meter is the one `OpenTelemetry::init()`
//! seats: a counter first recorded before it counts there from its next
//! record, and a policy run before it reports its reads from its next run. A
//! count is
//! not always an event's: a retry's line and event are told once the retry is
//! certain — as it is decided, or once its attempt's savepoint rolled back —
//! and its counter counts the call once it is sent again, so a retry the
//! policy then refuses unsent — a breaker that opened, a rate with no token —
//! is told, and counted as the refusal its run ends on, never as a retry; and
//! a timeout of an attempt that left a retry to make is told and counts on no
//! counter, where the run's last attempt given up counts among the refusals.
//!
//! **A policy's state lives in its process.** Each replica keeps its own
//! breaker, bulkhead and rate, so a dependency failing for one replica is
//! refused by that one alone, a breaker opens on the failures its own replica
//! saw, and a rate limit counts the attempts its own replica sent. The state is
//! not swappable: no store shares it across replicas.

#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

/// This crate's span target — every line a policy files: at `debug` its
/// retries and the ones it gives up, an attempt's savepoint the database
/// could not settle, its waits for a token of the rate, the calls its
/// bulkhead and its rate refuse and its fallbacks answering, and at `warn`
/// its breaker's transitions.
pub const TARGET: &str = "nest_rs::resilience";

mod attempting;
#[cfg(feature = "reqwest")]
mod body;
mod breaker;
mod bulkhead;
mod call;
mod class;
mod config;
mod counters;
mod error;
mod events;
#[cfg(feature = "reqwest")]
mod held;
mod mechanisms;
#[cfg(feature = "reqwest")]
mod middleware;
mod millis;
mod module;
mod observed;
mod policy;
mod rate;
mod resilient;
mod run;
mod savepoint;
mod teller;
mod verdict;

pub use breaker::{BreakerPhase, BreakerState, BreakerStats};
pub use config::ResilienceConfig;
pub use error::{BreakerError, ResilienceError, ResilienceRefusal};
pub use events::{ResilienceEvent, ResilienceEvents};
#[cfg(feature = "reqwest")]
pub use middleware::ResilienceMiddleware;
pub use module::{ResilienceModule, ResilienceSetup};
pub use policy::ResiliencePolicy;

/// Runs a method calling a dependency under the policy a field of `self` holds,
/// with no closure and no `run` to call: `#[resilient(field)]` sends the call
/// once, `#[resilient(field, idempotent)]` again after a timeout or a failing
/// `Err`, and `timeout` and `retries` pin this method's own.
///
/// With no key, an `Err` counts as the class it carries says, read nearest
/// first: the error's own [`ToProblem`](nest_rs_core::ToProblem) — where the
/// method's type tells it, so a method generic over its error reads it only
/// where it bounds the error by `ToProblem` — then a
/// [`Problem`](nest_rs_core::Problem) in its chain, then, under the `reqwest`
/// feature, the status of a reqwest error in it — reqwest's own, as its
/// `error_for_status` makes one, or a `nest_rs::reqwest::ReqwestError`, which
/// its `for_status` builds keeping the `Retry-After` a `429` or a `503` asked,
/// a wait reqwest's own drops. Under that feature, beneath a failure of the
/// client's middlewares only a policy's refusal is read: a status or a
/// problem there may be another request's, a token fetch's. A request reqwest
/// refused a header of — a name or a value it does not take, as a client's
/// input makes — was never built, and is read before any status the error
/// says: counted nowhere and sent once, no fallback in its place, the call's
/// own to mend; a URL reqwest refuses says no class. The error's own
/// `ToProblem` says what its client is told, so one mapping every failure of
/// its dependency to one status classes them all alike; handing its cause's
/// problem on leaves the class to the status beneath. A status a retry may cure
/// (`408`, `429`, `500`, `502`, `503`, `504`, and what RFC 9110 has a client
/// read as a server's error, a `5xx` no registry names and one past `599`) is
/// the dependency failing: a
/// failure in the breaker, sent again when the method is idempotent, after the
/// wait asked. Any other status is the dependency's answer: counted in neither
/// direction, sent once, and answered as it is, no fallback in its place. A
/// refusal unsent of another policy the error passes on — an open breaker, a
/// full bulkhead, a reached rate limit — sent this dependency nothing: counted
/// nowhere and sent once, its fallback still answering. An `Err` saying no
/// class is a failure.
///
/// `retry_if`, `retry_ok_if` and `record_if` written decide their axis alone —
/// which `Err` and which `Ok` is sent again, which `Err` is a failure in the
/// circuit breaker, any other `Err` counting there as neither a failure nor a
/// success; `fallback` names the method answering in place of the error a run
/// ends on, and `fallback_if` which errors it answers for; `cancel` names the
/// attempt's [`CancellationToken`] in the body. The method's error is a
/// [`std::error::Error`], run once or again: its chain is the `error` of the
/// line a retry files and of the `warn` its failure files when it opens the
/// breaker.
///
/// ```
/// use std::sync::Arc;
/// use std::sync::atomic::{AtomicU32, Ordering};
/// use std::time::Duration;
///
/// use nest_rs_core::{App, Problem, ToProblem, code, injectable, instance, module};
/// use nest_rs_resilience::{
///     CancellationToken, ResilienceConfig, ResilienceError, ResilienceModule, ResiliencePolicy,
///     resilient,
/// };
///
/// #[instance]
/// pub struct Courier;
///
/// #[derive(Debug, thiserror::Error)]
/// #[error("the courier did not answer")]
/// pub struct CourierDown;
///
/// /// The courier's own API, down here: its failure, never the caller's input,
/// /// is the `Err` the breaker counts.
/// async fn courier_api(_parcel: &str) -> Result<(), CourierDown> {
///     Err(CourierDown)
/// }
///
/// /// What the courier's scale answers when it weighs nothing.
/// #[derive(Debug, thiserror::Error)]
/// pub enum NoWeight {
///     #[error("the scale is busy")]
///     Busy,
///     #[error("the scale did not answer")]
///     Down,
///     #[error("the courier knows no such parcel")]
///     Unknown,
/// }
///
/// /// The class each says: a busy scale is a `503`, sent again; a parcel the
/// /// courier does not know its `404`, the courier's answer; a scale that did
/// /// not answer says none, a failure.
/// impl ToProblem for NoWeight {
///     fn to_problem(&self) -> Option<Problem> {
///         match self {
///             Self::Busy => Some(Problem::new(503, code::UNAVAILABLE)),
///             Self::Down => None,
///             Self::Unknown => Some(Problem::new(404, code::NOT_FOUND)),
///         }
///     }
/// }
///
/// /// The courier's scale: busy the first time it is asked, down for a parcel
/// /// too heavy for it, and knowing no parcel whose reference is empty. It
/// /// stops the work it started once `stop` is cancelled.
/// async fn courier_scale(
///     parcel: &str,
///     asked: u32,
///     stop: CancellationToken,
/// ) -> Result<u32, NoWeight> {
///     match parcel {
///         _ if stop.is_cancelled() => Err(NoWeight::Busy),
///         "" => Err(NoWeight::Unknown),
///         "HEAVY" => Err(NoWeight::Down),
///         _ if asked == 0 => Err(NoWeight::Busy),
///         _ => Ok(5),
///     }
/// }
///
/// #[injectable]
/// pub struct ShipmentsService {
///     #[inject]
///     courier: Arc<ResiliencePolicy<Courier>>,
///     weighings: AtomicU32,
/// }
///
/// impl ShipmentsService {
///     #[resilient(courier, idempotent, timeout = "2s")]
///     pub async fn track(&self, parcel: &str) -> Result<String, ResilienceError<CourierDown>> {
///         Ok(format!("{parcel} is on its way"))
///     }
///
///     #[resilient(courier)]
///     pub async fn ship(&self, parcel: String) -> Result<(), ResilienceError<CourierDown>> {
///         courier_api(&parcel).await
///     }
///
///     /// No key says how an answer counts: the error says its class. A busy
///     /// scale is asked again; a parcel the courier does not know is its
///     /// answer, sent once and counted nowhere, with no fallback in its place;
///     /// and while the policy refuses the call or the scale fails, the weight
///     /// declared answers.
///     #[resilient(courier, idempotent, fallback = as_declared, cancel = token)]
///     pub async fn weigh(
///         &self,
///         parcel: &str,
///         declared: u32,
///     ) -> Result<u32, ResilienceError<NoWeight>> {
///         let asked = self.weighings.fetch_add(1, Ordering::Relaxed);
///         courier_scale(parcel, asked, token).await
///     }
///
///     /// The fallback: `weigh`'s arguments, in order, then the error its run
///     /// ended on, answering what `weigh` answers.
///     async fn as_declared(
///         &self,
///         parcel: &str,
///         declared: u32,
///         error: ResilienceError<NoWeight>,
///     ) -> Result<u32, ResilienceError<NoWeight>> {
///         Ok(declared)
///     }
/// }
///
/// /// The example's own pin: a millisecond between attempts.
/// fn briefly() -> ResilienceConfig {
///     ResilienceConfig {
///         backoff_first: Duration::from_millis(1),
///         ..ResilienceConfig::default()
///     }
/// }
///
/// #[module(
///     imports = [ResilienceModule::for_root((Courier, briefly()))],
///     providers = [ShipmentsService],
/// )]
/// pub struct ShipmentsModule;
///
/// # #[nest_rs_core::main]
/// # async fn main() -> anyhow::Result<()> {
/// let app = App::builder().module::<ShipmentsModule>().build().await?;
/// let shipments = app.container().get::<ShipmentsService>().expect("provided");
/// let courier = app.container().get::<ResiliencePolicy<Courier>>().expect("provided");
/// assert_eq!(shipments.track("PARCEL-1").await?, "PARCEL-1 is on its way");
/// assert!(matches!(
///     shipments.ship("PARCEL-2".to_owned()).await,
///     Err(ResilienceError::Failed(CourierDown))
/// ));
/// // A busy scale's `503` is asked again, and the scale answers.
/// assert_eq!(shipments.weigh("PARCEL-3", 8).await?, 5);
/// // A scale that does not answer says no class: a failure, asked again, then
/// // answered by the weight declared.
/// assert_eq!(shipments.weigh("HEAVY", 8).await?, 8);
/// // The courier's answer, its `404`, comes back as it is, counted nowhere.
/// let before = courier.breaker_stats().expect("a breaker");
/// assert!(matches!(
///     shipments.weigh("", 8).await,
///     Err(ResilienceError::Failed(NoWeight::Unknown))
/// ));
/// let after = courier.breaker_stats().expect("a breaker");
/// assert_eq!((after.outcomes, after.failures), (before.outcomes, before.failures));
/// // While the policy refuses the call, the weight declared answers.
/// courier.open_breaker(Duration::from_secs(30))?;
/// assert_eq!(shipments.weigh("PARCEL-4", 8).await?, 8);
/// # Ok(())
/// # }
/// ```
pub use nest_rs_resilience_macros::resilient;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    // No expansion names `Judging`: listed so rustc's notes on its builder methods
    // name it by this path, never by its private module.
    pub use crate::resilient::{
        ChainedError, Fallback, FallbackIf, Judge, Judging, PolicyField, ProblemProbe, RecordIf,
        ResilientAnswer, ResilientMethod, RetryIf, RetryOkIf, attempt, fall_back,
        fall_back_by_class, judging, policy, resilient_method, run, run_cancellable,
        run_idempotent, run_idempotent_cancellable, tied,
    };
}

/// What an attempt is handed when its call takes one — a closure run through
/// [`ResiliencePolicy::run_cancellable`] or
/// [`ResiliencePolicy::run_idempotent_cancellable`], and a decorated method
/// whose `cancel` names it: cancelled when the policy gives
/// the attempt up, so work the call handed to another task stops with it.
pub use tokio_util::sync::CancellationToken;
