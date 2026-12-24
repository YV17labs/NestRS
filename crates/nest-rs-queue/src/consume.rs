//! What a job attempt *is*, written once for every backend and run by the
//! port's [`QueueWorker`](crate::QueueWorker): discovery of the `#[process]`
//! inventory, and [`attempt`], from the envelope to the `nest_rs::operation`
//! line.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nest_rs_config::Namespaced as _;
use nest_rs_core::__private::{
    Tail, UnitChains, caught_problem, dispatch, new_unit_context, settled,
};
use nest_rs_core::operation_log::{FiledOnce, Line, Unwinding};
use nest_rs_core::panic::panic_message;
use nest_rs_core::{
    Container, Correlation, Discovery, Failure, Handler, Outcome, Problem, ReachableProviders,
    RequestScope, UngatedDiscoveryError, UnitContext, with_request_scope,
};
use nest_rs_database::__private::run_unit_bounded;
use nest_rs_database::{ExecutorScope, UnitOfWork, UnitSpec};
use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionError};
use serde_json::Value;
use tracing::Instrument;

use crate::answer::dead_letters;
use crate::capability::unsupported;
use crate::checkpoint::CheckpointCell;
use crate::envelope::{self, Carried, Opened, Unusable};
use crate::inventory::{AttachedMethod, HandlerContext, JobHandler};
use crate::job_cipher::JobCipher;
use crate::{
    Attempt, CheckpointStore, Envelope, JobError, JobId, ProcessMethod, QueueBackend, QueueName,
    QueueView, TARGET, Throttle, backoff, unit,
};

/// A job span's `messaging.operation.name` and `messaging.operation.type`, per
/// OpenTelemetry's messaging conventions.
pub(crate) const PROCESS: &str = "process";

/// How long a job this consumer cannot read — a newer release's, or one encrypted
/// with a key its process does not hold — waits before it is delivered again, when
/// it is handed back: [`Disposition::Defer`](crate::Disposition::Defer).
pub const NEWER_RELEASE_WAIT: Duration = Duration::from_secs(60);

/// How long a job this consumer cannot read — a newer release's, or one encrypted
/// with a key its process does not hold — may go unread before it is
/// dead-lettered: a day, counted from the first time it was handed back unread
/// ([`Delivery::with_deferred_for`](crate::Delivery::with_deferred_for)) — or
/// from its push, on a backend that keeps no such record.
pub const NEWER_RELEASE_PATIENCE: Duration = Duration::from_secs(24 * 60 * 60);

/// How many deliveries of one record may end without an answer before the
/// port dead-letters the job without running it.
///
/// The retry budget counts attempts that answered; this counts the deliveries
/// that never did — a worker killed, frozen, or cut from the backend past its
/// lease.
pub const STALL_LIMIT: u32 = 3;

/// The boot's refusal of each declaration on `method` that `backend` does not
/// honour — every one, so a method declaring two is refused once for each.
pub(crate) fn unsupported_by<'a>(
    method: &'a ProcessMethod,
    backend: &'a QueueBackend,
) -> impl Iterator<Item = String> + 'a {
    crate::inventory::required_capabilities(method)
        .iter()
        .filter(|capability| !backend.capabilities().contains(*capability))
        .map(|capability| unsupported(capability, backend.name(), Some(method.name())))
}

/// The `#[process]` methods this app serves on `backend`: every entry whose
/// provider is reachable from the running app's root, with a boot `warn` for
/// each that is linked but unreachable, and every method a module the app
/// imported attached.
///
/// A container no app sealed is refused ([`UngatedDiscoveryError`]): discovery
/// never runs ungated. The boot fails — naming every offender at once — when a
/// reachable method drains a queue whose name breaks the rule, declares
/// something `backend` cannot honour, or claims a queue another method already
/// drains. Checked after module-gating, so a method another app owns cannot
/// fail this app's boot.
pub fn discover(
    container: &Container,
    backend: &QueueBackend,
) -> anyhow::Result<Vec<&'static ProcessMethod>> {
    let checked = check(reachable(container)?, backend, &encrypter(container)?)?;
    Ok(checked.into_iter().map(|(method, _)| method).collect())
}

/// The `#[process]` methods whose provider is reachable from the running app's
/// root, with a boot `warn` for each that is linked but unreachable, then the
/// attached ones, which are there only through a module the app imported; or a
/// refusal of a container no app sealed.
pub(crate) fn reachable(
    container: &Container,
) -> Result<Vec<&'static ProcessMethod>, UngatedDiscoveryError> {
    let reachable = ReachableProviders::of(container, "#[process] method")?;
    let mut methods: Vec<&'static ProcessMethod> = Vec::new();
    for entry in nest_rs_core::inventory::iter::<ProcessMethod>() {
        if !reachable.reaches(entry.host_type_id()) {
            ::nest_rs_core::report_inert_host!(
                target: TARGET,
                what: "#[process] method",
                origin: entry.origin(),
                host: entry.host_type_id(),
                container: container,
                host = entry.site().handler().host_name(),
                method = entry.site().handler().method(),
                queue = entry.queue(),
            );
            continue;
        }
        methods.push(entry);
    }
    methods.extend(
        Discovery::new(container)
            .meta::<AttachedMethod>()
            .iter()
            .map(|found| found.meta.0),
    );
    Ok(methods)
}

/// `methods`, once each is one `backend` can serve, with the queue each drains:
/// the boot fails, naming every offender at once, on a queue name outside the
/// rule, a throttle window under a millisecond, a declaration `backend` cannot
/// honour, a queue declared `encrypted` with no key to encrypt under, or two
/// methods on one queue. Each method kept is announced.
pub(crate) fn check(
    methods: Vec<&'static ProcessMethod>,
    backend: &QueueBackend,
    encrypter: &Encrypter,
) -> anyhow::Result<Vec<(&'static ProcessMethod, QueueName)>> {
    let mut refusals = Vec::new();
    let mut checked = Vec::with_capacity(methods.len());
    for method in &methods {
        // An entry built by hand, not by the decorator, reaches the boot unchecked;
        // its name is code, so the boot names it.
        match QueueName::new(method.queue()) {
            Ok(queue) => checked.push((*method, queue)),
            Err(refused) => refusals.push(format!(
                "`{}` drains the queue {:?}, whose name is refused: {refused}",
                method.name(),
                method.queue(),
            )),
        }
        // A window under a millisecond is zero to a store counting in
        // milliseconds, and a zero window limits nothing.
        if let Some(throttle) = method.options().throttle()
            && throttle.window() < Throttle::MIN_WINDOW
        {
            refusals.push(format!(
                "`{}` declares a throttle window under a millisecond, which would limit nothing: \
                 a window is at least {:?}",
                method.name(),
                Throttle::MIN_WINDOW,
            ));
        }
        refusals.extend(unsupported_by(method, backend));
        if method.options().encrypted()
            && let Err(refused) = encrypter.require_key()
        {
            refusals.push(format!(
                "`{}` drains queue `{}`, whose payloads are encrypted, and {refused}",
                method.name(),
                method.queue(),
            ));
        }
    }
    if !refusals.is_empty() {
        anyhow::bail!("{}", refusals.join("\n"));
    }

    check_duplicate_queue_claims(&methods).map_err(anyhow::Error::msg)?;
    for method in &methods {
        let options = method.options();
        let throttle = options.throttle();
        tracing::info!(
            target: TARGET,
            host = method.site().handler().host_name(),
            method = method.site().handler().method(),
            queue = method.queue(),
            retries = options.retries(),
            concurrency = options.concurrency().get(),
            throttle_limit = throttle.map(|throttle| throttle.limit().get()),
            throttle_window_ms = throttle.map(|throttle| millis(throttle.window())),
            checkpoint = options.checkpoint().then_some(true),
            encrypted = options.encrypted().then_some(true),
            "mounted",
        );
    }
    Ok(checked)
}

/// Two `#[process]` methods may not drain one queue.
fn check_duplicate_queue_claims(methods: &[&ProcessMethod]) -> Result<(), String> {
    let mut claimants: BTreeMap<&'static str, Vec<&'static str>> = BTreeMap::new();
    for method in methods {
        claimants
            .entry(method.queue())
            .or_default()
            .push(method.name());
    }

    let clashes: Vec<String> = claimants
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(queue, names)| format!("queue {queue:?} ({})", names.join(" and ")))
        .collect();

    if clashes.is_empty() {
        return Ok(());
    }
    Err(format!(
        "duplicate queue claim: {} — a queue is drained by one `#[process]` method, so a second \
         one would take an unpredictable share of its jobs. Give the other method its own queue, \
         or fold the two bodies into one and raise its `concurrency`.",
        clashes.join(", "),
    ))
}

/// How one attempt ended, in the port's vocabulary; the adapter translates it
/// into its backend's.
#[derive(Debug)]
#[non_exhaustive]
pub enum AttemptOutcome {
    /// The handler returned `Ok`, and its unit of work settled. The job is done:
    /// acknowledge it.
    Ok,
    /// The handler failed in a way another attempt could clear, and the
    /// method's retry budget holds another attempt. Run the job again once
    /// `after` has passed.
    ///
    /// `after` is `min(5 min, 1 s · 2^(n − 1))` for failed attempt `n`, scaled by
    /// a jitter between 0.8 and 1.2 derived from the job's id and `n`, unless the
    /// failure's [`Problem`] asks for longer with `with_retry_after`: then what it
    /// asked, up to an hour, stretched by up to a fifth drawn the same way, so
    /// it never runs earlier and jobs one answer refused together come back
    /// apart.
    ///
    /// The [`Delivery`] already counts the next attempt. A backend declaring
    /// [`DelayedPush`](crate::Capability::DelayedPush) re-files
    /// [`Delivery::retry_envelope`] to become available once `after` has passed,
    /// then acknowledges this delivery. One without it waits `after` itself —
    /// giving up the wait, never the job, when the worker shuts down — and calls
    /// [`attempt`] again with the same delivery.
    Retry {
        /// How long the job waits before its next attempt.
        after: Duration,
    },
    /// The job is done failing — deterministically (an undeserializable
    /// payload, a pipe rejection, a missing provider, a panic, an envelope of
    /// an older version), or retryably on its last attempt: dead-letter it.
    ///
    /// The record an adapter keeps of the failure is
    /// [`error_message`](fn@nest_rs_core::error_message)'s rendering, never the
    /// error's own `Display` (it may spell a decode failure in serde's words) or
    /// its `source` alone (it drops what a `.context(…)` wrapped).
    DeadLetter(JobError),
    /// This consumer cannot read the job — a newer release sealed it, or it is
    /// encrypted with a key its process does not hold: nothing ran and no attempt
    /// is spent. Hand the stored record
    /// back **as it was stored** — [`Delivery::retry_envelope`] answers it
    /// unchanged — to be delivered again once `after` has passed, and
    /// acknowledge this delivery; a backend that counted an attempt start for
    /// it takes the start back, as for any delivery handed back without an
    /// answer, and one that keeps how long a job has waited unread records the
    /// first such hand-back ([`Delivery::with_deferred_for`]). `after` is
    /// [`NEWER_RELEASE_WAIT`], for [`NEWER_RELEASE_PATIENCE`] at the most.
    Defer {
        /// How long the job waits before it is delivered again.
        after: Duration,
    },
}

/// One job as its backend delivered it — what every attempt at it reads.
///
/// Built once per delivery by the adapter and handed to each [`attempt`] a retry
/// budget runs inside it.
#[non_exhaustive]
pub struct Delivery {
    backend: &'static QueueBackend,
    queue: QueueName,
    id: JobId,
    attempt: u32,
    /// How many earlier deliveries of this record ended without an answer.
    stalls: u32,
    /// How long the backend has handed the job back unread, when it keeps that
    /// — see [`Delivery::with_deferred_for`].
    deferred_for: Option<Duration>,
    unique_key: Option<String>,
    backend_id: Option<Arc<str>>,
    message: Value,
    checkpoints: Option<Arc<CheckpointCell>>,
    /// The trace the first attempt minted when the stored value carried none:
    /// every later attempt at this delivery runs inside it.
    minted: Option<Correlation>,
    /// Whether the lines said once per delivery — a legacy payload, an
    /// unusable key — have been filed.
    announced: bool,
}

impl Delivery {
    /// The job `backend` fetched from `queue`, as it stored it: the sealed
    /// envelope, or any value a foreign producer wrote.
    ///
    /// The job's [`JobId`], the attempt it is at and its unique key are read out
    /// of the envelope here. A value naming no usable id — one no push of this
    /// release wrote — runs under an id minted for this delivery, as attempt 1.
    pub fn new(backend: &'static QueueBackend, queue: QueueName, message: Value) -> Self {
        let identity = envelope::identify(&message);
        Self {
            backend,
            queue,
            id: identity.id.unwrap_or_else(JobId::mint),
            attempt: identity.attempt.unwrap_or(1),
            stalls: 0,
            deferred_for: None,
            unique_key: identity.unique_key,
            backend_id: None,
            message,
            checkpoints: None,
            minted: None,
            announced: false,
        }
    }

    /// The backend's own id for the stored record — reported beside the job's
    /// [`JobId`] as `backend_id`, never in its place.
    pub fn with_backend_id(mut self, backend_id: impl Into<String>) -> Self {
        self.backend_id = Some(Arc::from(backend_id.into()));
        self
    }

    /// How many times the backend handed this record over, this delivery
    /// included: every earlier one ended without an answer, and past
    /// [`STALL_LIMIT`] of them the job is dead-lettered without running.
    pub(crate) fn with_delivery_count(mut self, count: u32) -> Self {
        self.stalls = count.saturating_sub(1);
        self
    }

    /// How long the backend has handed this job back unread — since the first of
    /// an unbroken run of [`AttemptOutcome::Defer`] answers, zero when there is
    /// none — for a backend that can keep it per job; without it, the port counts
    /// from the job's push, delay included.
    ///
    /// A backend keeps the instant of the first hand-back answering `Defer`,
    /// clears it once a delivery reads the job or the job settles, and passes how
    /// long ago that was.
    pub fn with_deferred_for(mut self, waited: Duration) -> Self {
        self.deferred_for = Some(waited);
        self
    }

    /// Keep this job's checkpoint in `store` — for a method whose options
    /// declare a checkpoint. The store is the job's: keyed by [`id`](Self::id).
    pub fn with_checkpoint(mut self, store: Arc<dyn CheckpointStore>) -> Self {
        self.checkpoints = Some(Arc::new(CheckpointCell::new(store, self.queue.clone())));
        self
    }

    /// The queue the job was fetched from.
    pub fn queue(&self) -> &QueueName {
        &self.queue
    }

    /// The job's id — the one its push returned, the same across its attempts.
    pub fn id(&self) -> &JobId {
        &self.id
    }

    /// The attempt the next call to [`attempt`] runs, from 1: the envelope's —
    /// or the backend's count of attempts started, when that is later — then
    /// one more after each [`AttemptOutcome::Retry`].
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// The unique key the job was pushed under, which the backend releases when
    /// the job reaches its terminal outcome.
    pub fn unique_key(&self) -> Option<&str> {
        self.unique_key.as_deref()
    }

    /// The record to re-file for the attempt an [`AttemptOutcome::Retry`]
    /// announced: the stored envelope, stamped with the job's id and the next
    /// attempt's number, carrying the trace every attempt at the job shares.
    ///
    /// For a job a newer release sealed — [`AttemptOutcome::Defer`] — it is the
    /// stored record unchanged, which this consumer cannot re-seal.
    pub fn retry_envelope(&self) -> Envelope {
        envelope::retry(
            &self.message,
            &self.id,
            self.attempt,
            self.minted.as_ref(),
            self.announced,
        )
    }
}

/// Run the attempt `delivery` is at (1 for the first) of `method` — the whole of
/// what an attempt is, from the envelope to the line that reports it.
///
/// A retryable failure is [`AttemptOutcome::Retry`] while the attempt is within
/// `retries` re-runs of the first — and the delivery counts the next one — and
/// [`AttemptOutcome::DeadLetter`] on the last, so an adapter never counts. A
/// delivery past [`STALL_LIMIT`] is dead-lettered without running.
///
/// A job this consumer cannot read — a newer release sealed it, or it is encrypted
/// with a key its process does not hold — runs nothing and answers
/// [`AttemptOutcome::Defer`], until it has waited unread past
/// [`NEWER_RELEASE_PATIENCE`] — or at once when it names no id this release
/// reads — when it is dead-lettered.
///
/// An attempt its driver drops still files its `queue.job` line, with
/// [`CANCELLED`](nest_rs_core::operation_log::CANCELLED).
///
/// The attempt is one unit of work, run through `unit_of_work` — the binding the
/// worker resolved once — or bare without one, around the pipeline its
/// method's site composed on `container`: the app's, the method's and its
/// block's interceptors and exception filters, then the method.
pub async fn attempt(
    method: &'static ProcessMethod,
    delivery: &mut Delivery,
    container: Container,
    unit_of_work: Option<Arc<dyn UnitOfWork>>,
) -> AttemptOutcome {
    let encrypter = match encrypter(&container) {
        Ok(encrypter) => encrypter,
        Err(refused) => return AttemptOutcome::DeadLetter(JobError::abort(refused)),
    };
    attempt_in(
        method,
        delivery,
        Arc::new(RequestScope::new(container)),
        unit_of_work,
        &encrypter,
    )
    .await
}

/// What reads and writes the encrypted jobs of an app: over no key where it
/// resolved none, as a suite attaching a bare worker does. A purpose declared at
/// two places is refused here too: a driver of the app's own may check none.
pub(crate) fn encrypter(container: &Container) -> anyhow::Result<Encrypter> {
    if container.get::<EncryptionConfig>().is_none() {
        return Ok(Encrypter::default());
    }
    Encrypter::of(container)
}

/// [`attempt`] under `scope`, the one a worker shares between its attempts
/// when no provider is request-scoped.
pub(crate) async fn attempt_in(
    method: &'static ProcessMethod,
    delivery: &mut Delivery,
    scope: Arc<RequestScope>,
    unit_of_work: Option<Arc<dyn UnitOfWork>>,
    encrypter: &Encrypter,
) -> AttemptOutcome {
    let readable = readable(delivery, encrypter);
    if let Err(unread) = &readable
        && let Some(waited) = waited_unread(delivery)
        && waited < NEWER_RELEASE_PATIENCE
    {
        return hand_back(delivery, unread, waited).await;
    }
    if let (Ok(Some(cipher)), Some(checkpoints)) = (&readable, &delivery.checkpoints) {
        checkpoints.encrypt_with(cipher.clone());
    }
    let attempt = delivery.attempt;
    let retries = method.options().retries();
    let last = attempt > retries;
    let message = &delivery.message;
    let (payload, inherited, minted_trace, unversioned, unusable, carried) = match &readable {
        // Past its patience: nothing is opened, and the job's own trace is
        // what its dead letter is filed in.
        Err(_) => (
            Ok(Cow::Borrowed(&Value::Null)),
            envelope::unread_trace(message),
            false,
            false,
            Unusable::default(),
            Carried::default(),
        ),
        Ok(cipher) => match envelope::open(message, delivery.queue.as_str(), cipher.as_ref()) {
            Ok(Opened::Sealed {
                payload,
                correlation,
                minted,
                unusable,
                carried,
            }) => (Ok(payload), correlation, minted, false, unusable, carried),
            Ok(Opened::Unversioned(value)) => (
                Ok(Cow::Borrowed(value)),
                None,
                false,
                true,
                Unusable::default(),
                Carried::default(),
            ),
            Err(refused) => (
                Err(refused),
                None,
                false,
                false,
                Unusable::default(),
                Carried::default(),
            ),
        },
    };
    let in_clear = method.options().encrypted() && matches!(readable, Ok(None)) && payload.is_ok();
    let input = match (readable, payload) {
        (Err(unread), _) => Input::Unread {
            unread,
            waited: waited_unread(delivery),
        },
        _ if delivery.stalls >= STALL_LIMIT => Input::Stalled {
            deliveries: delivery.stalls.saturating_add(1),
        },
        // A site the worker composed at boot is read back; only an attempt
        // driven without a worker composes it here.
        (Ok(_), Ok(payload)) => match method.site().chains(scope.root()) {
            Ok(chains) => Input::Payload(payload, chains),
            Err(refused) => Input::Refused(JobError::abort(refused)),
        },
        (Ok(_), Err(refused)) => Input::Refused(refused),
    };
    // One trace per job: the producer's, continued, or one minted at the first
    // attempt — which a re-filed record carries marked as minted, never as the producer's.
    let continued_trace = !minted_trace
        && inherited
            .as_ref()
            .is_some_and(Correlation::parent_is_remote);
    let correlation = match (inherited, &delivery.minted) {
        (Some(continued), _) if continued.parent_is_remote() => continued,
        (_, Some(first)) => first.child(),
        (minted, None) => {
            let first = minted.unwrap_or_else(|| Correlation::minted(None));
            delivery.minted = Some(first.clone());
            first
        }
    };
    let first_opening = !delivery.announced;
    delivery.announced = true;
    let queue = delivery.queue.as_str();
    let handler = method.site().handler();
    // `.instrument`, never an entered guard held across `.await`.
    let span = nest_rs_core::operation_span!(
        unit::JOB,
        &correlation,
        otel.name = %format_args!("{PROCESS} {queue}"),
        messaging.system = delivery.backend.name(),
        messaging.operation.name = PROCESS,
        messaging.operation.type = PROCESS,
        messaging.destination.name = queue,
        messaging.message.id = %delivery.id,
        backend_id = delivery.backend_id.as_deref(),
        host = handler.host_name(),
        method = handler.method(),
        attempt,
        continued_trace,
    );
    let identity = JobIdentity {
        queue: delivery.queue.clone(),
        handler,
        job_id: delivery.id.clone(),
        backend_id: delivery.backend_id.clone(),
        attempt,
    };
    let context = HandlerContext {
        container: scope.root().clone(),
        checkpoints: delivery.checkpoints.clone(),
        attempt: Attempt::new(delivery.id.clone(), attempt, delivery.queue.clone()),
    };
    // The ambient context too: a job the body pushes seals *this* trace and
    // what crossed with the job, and every line below reads its trace ids off
    // it, not off the span.
    let unit = carried.install(async move {
        tracing::debug!(target: TARGET, attempt, "job started");
        // Said once per delivery: a retry is not a second legacy job.
        if first_opening {
            if unversioned {
                tracing::warn!(
                    target: TARGET,
                    queue = %identity.queue,
                    job_id = %identity.job_id,
                    hint = "producer predates the wire envelope; drain the queue to clear legacy jobs",
                    "processed an unversioned job payload",
                );
            }
            if in_clear {
                tracing::warn!(
                    target: TARGET,
                    queue = %identity.queue,
                    job_id = %identity.job_id,
                    hint = "a producer from before the queue was declared `encrypted` pushed it: \
                            finish rolling the producers forward",
                    "job stored in clear on an encrypted queue",
                );
            }
            if unusable.any() {
                // The keys are listed in a field of their own: a field called
                // `actor_id` would read as the actor the line names.
                tracing::warn!(
                    target: TARGET,
                    queue = %identity.queue,
                    job_id = %identity.job_id,
                    unusable = %unusable.keys(),
                    hint = %unusable.hint(),
                    "job envelope carries keys this consumer cannot use",
                );
            }
        }
        run(
            method,
            input,
            context,
            identity,
            unit_of_work.as_ref(),
            last,
        )
        .await
    });
    let outcome = with_request_scope(Some(scope), correlation, unit)
        .instrument(span)
        .await;
    if matches!(outcome, AttemptOutcome::Retry { .. }) {
        delivery.attempt = attempt.saturating_add(1);
    }
    outcome
}

/// Why a consumer cannot read a job another one may.
#[derive(Debug)]
enum Unread {
    /// A newer release sealed it, under wire-format `version`.
    NewerRelease { version: u64 },
    /// It is encrypted with a key this process does not hold.
    UnknownKey { key_id: String, held: Vec<String> },
}

/// What reads the payload `delivery`'s record holds — nothing for a clear one —
/// or why this consumer cannot.
fn readable(delivery: &Delivery, encrypter: &Encrypter) -> Result<Option<JobCipher>, Unread> {
    let record = &delivery.message;
    if let Some(version) = envelope::newer_version(record) {
        return Err(Unread::NewerRelease { version });
    }
    let Some(stored) = envelope::encrypted(record) else {
        return Ok(None);
    };
    match encrypter.with_key_of(stored) {
        Ok(encrypter) => Ok(Some(JobCipher::new(
            encrypter,
            &delivery.queue,
            &delivery.id,
            envelope::tenant_id(record),
        ))),
        Err(EncryptionError::UnknownKey { key_id, held }) => {
            Err(Unread::UnknownKey { key_id, held })
        }
        // No text an `Encrypter` writes: the envelope refuses it.
        Err(_) => Ok(None),
    }
}

/// How long a job this consumer cannot read has waited unread: the backend's
/// record when it keeps one, its push's age otherwise — and `None` when it
/// names no id this release reads, since nothing then follows it from one
/// delivery to the next and no wait can be counted.
fn waited_unread(delivery: &Delivery) -> Option<Duration> {
    let id = envelope::identify(&delivery.message).id?;
    Some(delivery.deferred_for.unwrap_or_else(|| id.age()))
}

/// Why a job no wait is counted for is dead-lettered at once.
const UNCOUNTED_WAIT: &str = "names no id this release reads, so no wait for it can be counted";

/// The remedy every line about a job a newer release sealed names.
const NEWER_RELEASE_REMEDY: &str = "a newer release sealed this job and only its consumers can \
     run it: finish rolling them forward, or, rolling back, keep one running until the queue \
     holds none of its jobs — a job still unread a day after it was first handed back is \
     dead-lettered, naming both versions, and kept with the dead letters for a consumer of that \
     release";

/// The remedy every line about a job encrypted with a key not held names.
fn unknown_key_remedy() -> String {
    format!(
        "the process that pushed this job holds a key this one does not: set the same keys on \
         every process, the one a rotation replaced in {} — a job still unread a day after it was \
         first handed back is dead-lettered, and kept with the dead letters for a consumer \
         holding its key",
        EncryptionConfig::PREVIOUS_KEYS.spellings(EncryptionConfig::NAMESPACE),
    )
}

/// The ids a line names, absent for none.
fn listed(ids: &[String]) -> Option<String> {
    (!ids.is_empty()).then(|| ids.join(", "))
}

/// Hand back a job this consumer cannot read, saying so once per delivery at
/// `warn`.
async fn hand_back(delivery: &mut Delivery, unread: &Unread, waited: Duration) -> AttemptOutcome {
    if !delivery.announced {
        delivery.announced = true;
        let correlation =
            envelope::unread_trace(&delivery.message).unwrap_or_else(|| Correlation::minted(None));
        let (queue, job_id) = (&delivery.queue, &delivery.id);
        with_request_scope(None, correlation, async {
            match unread {
                Unread::NewerRelease { version } => tracing::warn!(
                    target: TARGET,
                    queue = %queue,
                    job_id = %job_id,
                    version,
                    supported = crate::ENCRYPTED_WIRE_FORMAT_VERSION,
                    retry_after_ms = millis(NEWER_RELEASE_WAIT),
                    waited_ms = millis(waited),
                    patience_ms = millis(NEWER_RELEASE_PATIENCE),
                    hint = NEWER_RELEASE_REMEDY,
                    "job sealed by a newer release handed back unread",
                ),
                Unread::UnknownKey { key_id, held } => tracing::warn!(
                    target: TARGET,
                    queue = %queue,
                    job_id = %job_id,
                    key_id,
                    held_key_ids = listed(held),
                    retry_after_ms = millis(NEWER_RELEASE_WAIT),
                    waited_ms = millis(waited),
                    patience_ms = millis(NEWER_RELEASE_PATIENCE),
                    hint = %unknown_key_remedy(),
                    "job encrypted with a key this process does not hold handed back unread",
                ),
            }
        })
        .await;
    }
    AttemptOutcome::Defer {
        after: NEWER_RELEASE_WAIT,
    }
}

pub(crate) fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Dead-letter a delivery the worker cannot run — a record its backend could
/// not hand over, or one that is not JSON — as a unit of work of its own, and
/// hand back the error the job is dead-lettered with.
pub async fn refuse(
    backend: &'static QueueBackend,
    queue: &QueueName,
    backend_id: Option<&str>,
    error: JobError,
) -> JobError {
    let started = Instant::now();
    let correlation = Correlation::minted(None);
    let span = nest_rs_core::operation_span!(
        unit::JOB,
        &correlation,
        otel.name = %format_args!("{PROCESS} {queue}"),
        messaging.system = backend.name(),
        messaging.operation.name = PROCESS,
        messaging.operation.type = PROCESS,
        messaging.destination.name = queue.as_str(),
        backend_id,
        attempt = 1u32,
    );
    let line_span = span.clone();
    with_request_scope(None, correlation, async move {
        tracing::error!(
            target: TARGET,
            queue = queue.as_str(),
            backend_id,
            error = %nest_rs_core::error_message(&error),
            "job dead-lettered: undeliverable",
        );
        nest_rs_core::operation_line!(
            unit::JOB,
            span: &line_span,
            outcome: nest_rs_core::operation_log::ERROR,
            started: started,
            queue = queue.as_str(),
            backend_id,
            attempt = 1u32,
        );
        error
    })
    .instrument(span)
    .await
}

/// What an attempt runs on.
enum Input<'a> {
    /// The payload the envelope carried, for the handler, and the pipeline its
    /// method's site composed.
    Payload(Cow<'a, Value>, Arc<UnitChains>),
    /// Nothing: the envelope was refused, and this is why.
    Refused(JobError),
    /// Nothing: the record was handed over `deliveries` times, and every
    /// delivery before this one ended without an answer — past [`STALL_LIMIT`].
    Stalled {
        /// How many times the record was handed over, this delivery included.
        deliveries: u32,
    },
    /// Nothing: this consumer cannot read the job, and it has waited unread past
    /// [`NEWER_RELEASE_PATIENCE`] — or names no id, so no wait can be counted.
    Unread {
        unread: Unread,
        /// How long it waited unread, when that can be counted.
        waited: Option<Duration>,
    },
}

/// Why an attempt ran nothing.
enum Unrun {
    /// The record's deliveries past [`STALL_LIMIT`] ended without an answer.
    Stalled { deliveries: u32 },
    /// This consumer cannot read the job, and none that can did in time.
    Unread {
        unread: Unread,
        waited: Option<Duration>,
    },
}

/// What one job attempt is, for the line that reports it ran: `tracing` cannot
/// read a span's fields back, and a log line renders none of them.
struct JobIdentity {
    queue: QueueName,
    handler: &'static Handler,
    job_id: JobId,
    backend_id: Option<Arc<str>>,
    attempt: u32,
}

/// An attempt's `queue.job` line: with the outcome the attempt settled on, or
/// — dropped before it settled — `cancelled`.
struct JobLine {
    identity: JobIdentity,
    started: Instant,
    span: tracing::Span,
}

impl JobLine {
    /// Opened first thing inside the attempt, so the span current here is the
    /// attempt's own. The handler's panics are caught before the line is
    /// filed: an unwind dropping it is the port's own.
    fn open(identity: JobIdentity) -> FiledOnce<Self> {
        FiledOnce::new(
            Self {
                identity,
                started: Instant::now(),
                span: tracing::Span::current(),
            },
            Unwinding::Own,
        )
    }
}

impl Line for JobLine {
    fn file(&mut self, outcome: &'static str) {
        let identity = &self.identity;
        nest_rs_core::operation_line!(
            unit::JOB,
            span: &self.span,
            outcome: outcome,
            started: self.started,
            queue = %identity.queue,
            host = identity.handler.host_name(),
            method = identity.handler.method(),
            job_id = %identity.job_id,
            backend_id = identity.backend_id.as_deref(),
            attempt = identity.attempt,
        );
    }
}

/// Run one job's attempt — or refuse the envelope it would have run on — and
/// turn the outcome into the event it logs plus the [`AttemptOutcome`] the
/// adapter translates.
///
/// | outcome | event | [`AttemptOutcome`] |
/// | --- | --- | --- |
/// | `Ok(())` | *(the operation line alone)* | `Ok` |
/// | a layer acknowledged it without running it | `job acknowledged without running` (`debug`) | `Ok` |
/// | a failure a layer answered by acknowledging it | `job failed; a layer acknowledged it, …` (`warn`) | `Ok` |
/// | non-retryable `Err` | `job dead-lettered: non-retryable failure` (`error`) | `DeadLetter` |
/// | retryable `Err`, budget left | `job failed; will retry within the budget` (`warn`) | `Retry` |
/// | retryable `Err`, last attempt | `job dead-lettered: retry budget spent` (`error`) | `DeadLetter` |
/// | **panic** | `job dead-lettered: handler panicked` (`error`) | `DeadLetter` |
/// | deliveries past [`STALL_LIMIT`] ended without an answer | `job dead-lettered: its deliveries ended without an answer past the stall limit` (`error`) | `DeadLetter` |
/// | a newer release's, unread past the patience | `job dead-lettered: a newer release sealed it, and none of its consumers ran it in time` (`error`) | `DeadLetter` |
/// | encrypted with a key not held, unread past the patience | `job dead-lettered: it is encrypted with a key none of its consumers held in time` (`error`) | `DeadLetter` |
///
/// The panic is caught **here**: a backend's panic layer would unwind past the
/// per-job span and every event below.
async fn run(
    method: &'static ProcessMethod,
    input: Input<'_>,
    context: HandlerContext,
    identity: JobIdentity,
    unit_of_work: Option<&Arc<dyn UnitOfWork>>,
    last: bool,
) -> AttemptOutcome {
    let attempt = identity.attempt;
    let line = JobLine::open(identity);
    // `Err` when nothing ran, saying why.
    let outcome = match input {
        Input::Payload(payload, chains) => {
            let backend_id = line.identity.backend_id.clone();
            Ok(nest_rs_core::panic::contain(ran(
                method,
                &chains,
                &payload,
                context,
                backend_id,
                unit_of_work,
            ))
            .await)
        }
        Input::Refused(refused) => Ok(Ok(Ran::Failed(refused))),
        Input::Stalled { deliveries } => Err(Unrun::Stalled { deliveries }),
        Input::Unread { unread, waited } => Err(Unrun::Unread { unread, waited }),
    };
    let (settled, result) = match outcome {
        Err(Unrun::Unread {
            unread: Unread::UnknownKey { key_id, held },
            waited,
        }) => {
            tracing::error!(
                target: TARGET,
                key_id,
                held_key_ids = listed(&held),
                waited_ms = waited.map(millis),
                patience_ms = millis(NEWER_RELEASE_PATIENCE),
                hint = %unknown_key_remedy(),
                "job dead-lettered: it is encrypted with a key none of its consumers held in time",
            );
            let why = match waited {
                Some(_) => "waited unread past the day it is given",
                None => UNCOUNTED_WAIT,
            };
            let dead_letter = JobError::abort(format!(
                "job encrypted with key {key_id}, which this consumer does not hold, {why}; its \
                 record is kept with the dead letters for a consumer holding that key"
            ));
            nest_rs_core::operation_log::record_cause(
                &line.span,
                &nest_rs_core::error_message(&dead_letter),
            );
            (
                nest_rs_core::operation_log::ERROR,
                AttemptOutcome::DeadLetter(dead_letter),
            )
        }
        Err(Unrun::Unread {
            unread: Unread::NewerRelease { version },
            waited,
        }) => {
            let supported = crate::ENCRYPTED_WIRE_FORMAT_VERSION;
            tracing::error!(
                target: TARGET,
                version,
                supported,
                waited_ms = waited.map(millis),
                patience_ms = millis(NEWER_RELEASE_PATIENCE),
                hint = NEWER_RELEASE_REMEDY,
                "job dead-lettered: a newer release sealed it, and none of its consumers ran it \
                 in time",
            );
            let why = match waited {
                Some(_) => "waited unread past the day this release gives a newer one's job",
                None => UNCOUNTED_WAIT,
            };
            let dead_letter = JobError::abort(format!(
                "job sealed by wire-format version {version}, which this consumer (version \
                 {supported}) cannot read, {why}; its record is kept with the dead letters for a \
                 consumer of that release"
            ));
            nest_rs_core::operation_log::record_cause(
                &line.span,
                &nest_rs_core::error_message(&dead_letter),
            );
            (
                nest_rs_core::operation_log::ERROR,
                AttemptOutcome::DeadLetter(dead_letter),
            )
        }
        Err(Unrun::Stalled { deliveries }) => {
            let unanswered = deliveries.saturating_sub(1);
            tracing::error!(
                target: TARGET,
                deliveries,
                stall_limit = STALL_LIMIT,
                "job dead-lettered: its deliveries ended without an answer past the stall limit",
            );
            let dead_letter = JobError::abort(format!(
                "{unanswered} deliveries of the job ended without an answer — the process running \
                 each was stopped, froze or lost the queue backend past its lease — so it is \
                 dead-lettered without running"
            ));
            nest_rs_core::operation_log::record_cause(
                &line.span,
                &nest_rs_core::error_message(&dead_letter),
            );
            (
                nest_rs_core::operation_log::ERROR,
                AttemptOutcome::DeadLetter(dead_letter),
            )
        }
        Ok(Ok(Ran::Done { method_ran })) => {
            if !method_ran {
                tracing::debug!(target: TARGET, attempt, "job acknowledged without running");
            }
            (nest_rs_core::operation_log::OK, AttemptOutcome::Ok)
        }
        Ok(Ok(Ran::Acknowledged(error))) => {
            let said = nest_rs_core::error_message(&error);
            nest_rs_core::operation_log::record_cause(&line.span, &said);
            tracing::warn!(
                target: TARGET,
                error = %said,
                "job failed; a layer acknowledged it, so it settles done and its writes rolled back",
            );
            (nest_rs_core::operation_log::ERROR, AttemptOutcome::Ok)
        }
        Ok(Ok(Ran::Failed(error))) if error.is_in_doubt() => {
            let said = nest_rs_core::error_message(&error);
            nest_rs_core::operation_log::record_cause(&line.span, &said);
            tracing::error!(
                target: TARGET,
                outcome = "in_doubt",
                error = %said,
                "job dead-lettered: its commit did not answer in time, and what it wrote may \
                 have landed",
            );
            (
                nest_rs_core::operation_log::ERROR,
                AttemptOutcome::DeadLetter(error),
            )
        }
        Ok(Ok(Ran::Failed(error))) if !error.retryable => {
            // `errors` is the member name HTTP and the WebSocket error frame use;
            // `error` is the whole chain, since a wrapper names no cause.
            let said = nest_rs_core::error_message(&error);
            nest_rs_core::operation_log::record_cause(&line.span, &said);
            tracing::error!(
                target: TARGET,
                error = %said,
                errors = error.details.as_ref().map(tracing::field::display),
                "job dead-lettered: non-retryable failure",
            );
            (
                nest_rs_core::operation_log::ERROR,
                AttemptOutcome::DeadLetter(error),
            )
        }
        Ok(Ok(Ran::Failed(error))) if last => {
            let said = nest_rs_core::error_message(&error);
            nest_rs_core::operation_log::record_cause(&line.span, &said);
            tracing::error!(
                target: TARGET,
                error = %said,
                attempts = attempt,
                "job dead-lettered: retry budget spent",
            );
            (
                nest_rs_core::operation_log::ERROR,
                AttemptOutcome::DeadLetter(error),
            )
        }
        Ok(Ok(Ran::Failed(error))) => {
            let retry_after =
                backoff::honouring(&line.identity.job_id, attempt, error.retry_after_secs);
            let said = nest_rs_core::error_message(&error);
            nest_rs_core::operation_log::record_cause(&line.span, &said);
            tracing::warn!(
                target: TARGET,
                error = %said,
                retry_after_ms = millis(retry_after),
                retry_after_asked_ms = error
                    .retry_after_secs
                    .map(|asked| millis(Duration::from_secs(asked.into()))),
                "job failed; will retry within the budget",
            );
            (
                nest_rs_core::operation_log::ERROR,
                AttemptOutcome::Retry { after: retry_after },
            )
        }
        Ok(Err(panic)) => {
            nest_rs_core::operation_log::record_cause(&line.span, &panic_message(panic.as_ref()));
            nest_rs_core::contained_panic!(
                target: TARGET,
                panic.as_ref(),
                "job dead-lettered: handler panicked",
            );
            (
                nest_rs_core::operation_log::PANIC,
                AttemptOutcome::DeadLetter(JobError::abort(panic_message(panic.as_ref()))),
            )
        }
    };

    line.file(settled);
    result
}

/// What one attempt's unit came to.
enum Ran {
    /// The unit succeeded: its method ran, or a layer acknowledged the job
    /// without running it.
    Done {
        /// Whether the method ran.
        method_ran: bool,
    },
    /// The unit failed, and a layer answered it by acknowledging the job.
    Acknowledged(JobError),
    /// The unit failed.
    Failed(JobError),
}

impl Ran {
    /// What `outcome` comes to. The view's one answer is acknowledging the
    /// job, so a failure answered is one a layer acknowledged.
    fn of(outcome: Outcome, method_ran: bool) -> Self {
        match outcome {
            Ok(_) => Self::Done { method_ran },
            Err(failure) if failure.is_answered() => Self::Acknowledged(job_error(failure)),
            Err(failure) => Self::Failed(job_error(failure)),
        }
    }
}

/// One attempt as a unit of work around its pipeline: the attempt's
/// [`QueueView`], its method's site, the method's call as the tail. The body
/// is cut at the method's `timeout`, failing it retryably; a commit is never
/// cut, and one still unanswered its binding's settle net past it is in doubt.
async fn ran(
    method: &'static ProcessMethod,
    chains: &UnitChains,
    payload: &Value,
    context: HandlerContext,
    backend_id: Option<Arc<str>>,
    unit_of_work: Option<&Arc<dyn UnitOfWork>>,
) -> Ran {
    let options = method.options();
    let timeout = options.timeout();
    let deadline = tokio::time::Instant::now() + timeout;
    let spec = UnitSpec::new(unit::JOB, ExecutorScope::Job, options.transaction())
        .with_job(context.attempt.job_ref());
    let mut view = QueueView::new(context.attempt.clone(), method.name(), backend_id);
    let mut tail = JobTail {
        handler: method.handler(),
        input: Some((payload, context)),
    };
    let outcome = run_unit_bounded(
        unit_of_work,
        spec,
        deadline,
        async {
            let mut cx = new_unit_context(method.site().handler(), &mut view, None, Some(deadline));
            dispatch(&mut cx, chains, &mut tail).await
        },
        Result::is_ok,
        |why| Err(Failure::from(JobError::unhonoured(why))),
        move || {
            Err(Failure::from(JobError::retry(
                nest_rs_core::JobTimeoutError::new(timeout),
            )))
        },
    )
    .await;
    Ran::of(outcome, tail.input.is_none())
}

/// The last step of an attempt's pipeline: the handler its decorator emitted,
/// called once with the payload and what the attempt hands it.
struct JobTail<'a> {
    handler: JobHandler,
    input: Option<(&'a Value, HandlerContext)>,
}

impl Tail for JobTail<'_> {
    async fn call(&mut self, _: &mut UnitContext<'_>) -> Outcome {
        let Some((payload, context)) = self.input.take() else {
            unreachable!("a unit runs its tail once");
        };
        (self.handler)(payload, context)
            .await
            .map(|()| settled())
            .map_err(Failure::from)
    }
}

/// The [`JobError`] a failed attempt settles on: the problem an exception
/// filter answered decides first, then a [`JobError`] keeps its disposition,
/// then a [`Problem`] in the failure's chain decides; anything else retries
/// within the budget. What decides also says how long the next attempt waits.
fn job_error(failure: Failure) -> JobError {
    let (retryable, details, retry_after_secs) = if let Some(problem) = caught_problem(&failure) {
        (!dead_letters(problem), None, problem.retry_after())
    } else if let Some(chosen) = failure.find::<JobError>() {
        (
            chosen.retryable,
            chosen.details.clone(),
            chosen.retry_after_secs,
        )
    } else {
        let problem = failure.find::<Problem>();
        (
            !problem.is_some_and(dead_letters),
            None,
            problem.and_then(Problem::retry_after),
        )
    };
    JobError {
        retryable,
        source: Box::new(Failed(failure)),
        details,
        retry_after_secs,
    }
}

/// A failed attempt's failure, carried as the source of the [`JobError`] it
/// settles on: said as its error is, its whole chain kept.
#[derive(Debug)]
struct Failed(Failure);

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.0.error(), f)
    }
}

impl Error for Failed {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(self.0.error())
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::future::Future;

    use nest_rs_testing::LogCapture;

    use super::*;
    use crate::ProcessOptions;
    use crate::inventory::process_method;
    use crate::testing::{AudioProcessor, SITE};

    /// The entry a decorator would submit for a method answering by `handler`.
    fn method_of(handler: JobHandler) -> &'static ProcessMethod {
        Box::leak(Box::new(process_method(
            module_path!(),
            "AudioProcessor::run",
            "audio",
            ProcessOptions::DEFAULT,
            TypeId::of::<AudioProcessor>,
            &SITE,
            handler,
        )))
    }

    /// Run the attempt `handler` answers, at `attempt`.
    async fn run_handler(handler: JobHandler, attempt: u32, last: bool) -> AttemptOutcome {
        let context = context();
        let chains = SITE.chains(&context.container).expect("the site composes");
        run(
            method_of(handler),
            Input::Payload(Cow::Owned(serde_json::json!({})), chains),
            context,
            identity(attempt),
            None,
            last,
        )
        .await
    }

    fn identity(attempt: u32) -> JobIdentity {
        JobIdentity {
            queue: QueueName::new("audio").expect("a valid name"),
            handler: SITE.handler(),
            job_id: JobId::mint(),
            backend_id: None,
            attempt,
        }
    }

    fn context() -> HandlerContext {
        HandlerContext {
            container: Container::builder().build().expect("the container builds"),
            checkpoints: None,
            attempt: Attempt::new(
                JobId::mint(),
                1,
                QueueName::new("audio").expect("a valid name"),
            ),
        }
    }

    type Handler<'a> = std::pin::Pin<Box<dyn Future<Output = Result<(), JobError>> + Send + 'a>>;

    async fn run_payload(handler: JobHandler, last: bool) -> AttemptOutcome {
        run_handler(handler, 1, last).await
    }

    fn linked(_job: &Value, _context: HandlerContext) -> Handler<'_> {
        Box::pin(async { Ok(()) })
    }

    // A `#[process]` method linked into this binary, as its decorator submits it.
    nest_rs_core::inventory::submit! {
        process_method(
            module_path!(),
            "AudioProcessor::linked",
            "audio",
            ProcessOptions::DEFAULT,
            TypeId::of::<AudioProcessor>,
            &SITE,
            linked,
        )
    }

    #[test]
    fn discovery_over_a_container_no_app_sealed_is_refused_naming_its_reader() {
        static BACKEND: QueueBackend = QueueBackend::new("memory", crate::Capabilities::NONE);
        let by_hand = Container::builder().build().expect("the container builds");

        let Err(refused) = discover(&by_hand, &BACKEND) else {
            panic!("an ungated discovery is refused, never served whole");
        };

        let ungated = refused
            .downcast_ref::<nest_rs_core::UngatedDiscoveryError>()
            .unwrap_or_else(|| panic!("not the ungated refusal: {refused:#}"));
        assert_eq!(ungated.reader, "#[process] method");
    }

    #[tokio::test]
    async fn a_panicking_handler_is_dead_lettered_with_an_event() {
        fn boom(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { panic!("deliberate panic for panic-2") })
        }

        let logs = LogCapture::install();
        // The default hook would print the panic and drown the test output.
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let result = run_payload(boom, false).await;
        std::panic::set_hook(previous);

        assert!(
            matches!(result, AttemptOutcome::DeadLetter(_)),
            "a panic is deterministic — it dead-letters instead of burning the retry budget",
        );

        let event = logs.expect_one(TARGET, "job dead-lettered: handler panicked");
        assert_eq!(
            event.level, "error",
            "at the docs' own production filter (`nest_rs::queue=warn`) it has to show",
        );
        assert_eq!(
            event.field(nest_rs_core::panic::FIELD).as_deref(),
            Some("deliberate panic for panic-2"),
            "the panic message rides on the shared `panic` field: {event:#?}",
        );
        let ran = logs.expect_one(nest_rs_core::operation_log::TARGET, unit::JOB.name());
        assert_eq!(
            ran.field("outcome").as_deref(),
            Some(nest_rs_core::operation_log::PANIC),
            "a panic is its own outcome, not a plain error: {ran:#?}",
        );
        assert!(ran.field("duration_ms").is_some());
    }

    #[tokio::test]
    async fn a_dead_lettered_pipe_rejection_logs_its_field_errors() {
        fn rejected(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async {
                Err(
                    JobError::abort("validation failed").with_details(Some(serde_json::json!({
                        "slug": [{ "code": "length" }],
                    }))),
                )
            })
        }

        let logs = LogCapture::install();
        let result = run_payload(rejected, false).await;
        assert!(
            matches!(result, AttemptOutcome::DeadLetter(_)),
            "a non-retryable failure dead-letters so the budget is never spent on it",
        );

        let event = logs.expect_one(TARGET, "job dead-lettered: non-retryable failure");
        let errors = event
            .field("errors")
            .unwrap_or_else(|| panic!("the dead-letter event carries `errors`: {event:#?}"));
        assert!(
            errors.contains("slug"),
            "and it names the offending field: {errors}"
        );
    }

    #[tokio::test]
    async fn a_dead_letter_without_detail_logs_no_errors_field() {
        fn bare(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { Err(JobError::abort("missing field `id`")) })
        }

        let logs = LogCapture::install();
        assert!(matches!(
            run_payload(bare, false).await,
            AttemptOutcome::DeadLetter(_)
        ));
        let event = logs.expect_one(TARGET, "job dead-lettered: non-retryable failure");
        assert!(
            event.field("errors").is_none(),
            "no detail ⇒ no field: {event:#?}"
        );
    }

    #[tokio::test]
    async fn every_other_outcome_keeps_its_own_event() {
        fn ok(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { Ok(()) })
        }
        fn fatal(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { Err(JobError::abort("missing field `id`")) })
        }
        fn transient(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { Err(JobError::retry("upstream timed out")) })
        }

        let logs = LogCapture::install();
        assert!(matches!(run_payload(ok, false).await, AttemptOutcome::Ok));
        assert!(matches!(
            run_payload(fatal, false).await,
            AttemptOutcome::DeadLetter(_)
        ));
        assert!(matches!(
            run_payload(transient, false).await,
            AttemptOutcome::Retry { .. }
        ));

        assert!(
            logs.find(TARGET, "job ok").is_empty(),
            "a successful job reports through `nest_rs::operation`, not twice",
        );
        assert_eq!(
            logs.expect_one(TARGET, "job dead-lettered: non-retryable failure")
                .level,
            "error",
        );
        assert_eq!(
            logs.expect_one(TARGET, "job failed; will retry within the budget")
                .level,
            "warn",
        );
    }

    #[tokio::test]
    async fn a_retryable_failure_with_budget_left_is_reported_before_it_runs_again() {
        fn flaky(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { Err(JobError::retry("the upstream API timed out")) })
        }

        let logs = LogCapture::install();
        let result = run_payload(flaky, false).await;
        assert!(
            matches!(result, AttemptOutcome::Retry { .. }),
            "a retryable failure with budget left is a `Retry`",
        );

        let event = logs.expect_one(TARGET, "job failed; will retry within the budget");
        assert_eq!(event.level, "warn");
        assert!(
            event
                .field("error")
                .is_some_and(|e| e.contains("upstream API")),
            "the event carries the cause the retry will hit again, got {:?}",
            event.fields,
        );
        let ran = logs.expect_one(nest_rs_core::operation_log::TARGET, unit::JOB.name());
        assert_eq!(
            ran.field("outcome").as_deref(),
            Some(nest_rs_core::operation_log::ERROR),
        );
        assert_eq!(ran.field("queue").as_deref(), Some("audio"));
        assert!(ran.field("duration_ms").is_some());
    }

    #[tokio::test]
    async fn a_failure_event_carries_every_cause_beneath_the_error() {
        fn wrapped(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async {
                Err(JobError::retry(crate::QueueError::backend(
                    std::io::Error::other("Job not found"),
                )))
            })
        }

        let logs = LogCapture::install();
        let outcome = run_payload(wrapped, false).await;
        assert!(matches!(outcome, AttemptOutcome::Retry { .. }));

        let event = logs.expect_one(TARGET, "job failed; will retry within the budget");
        assert_eq!(
            event.field("error").as_deref(),
            Some("the queue backend failed: Job not found"),
            "the wrapper alone names nothing an operator acts on: {:?}",
            event.fields,
        );
    }

    #[tokio::test]
    async fn a_retryable_failure_on_the_last_attempt_dead_letters_and_says_the_budget_is_spent() {
        fn flaky(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { Err(JobError::retry("the upstream API timed out")) })
        }

        let logs = LogCapture::install();
        let result = run_handler(flaky, 4, true).await;
        assert!(matches!(result, AttemptOutcome::DeadLetter(_)));

        let spent = logs.expect_one(TARGET, "job dead-lettered: retry budget spent");
        assert_eq!(spent.level, "error");
        assert_eq!(spent.field("attempts").as_deref(), Some("4"));
        assert!(
            logs.find(TARGET, "job failed; will retry within the budget")
                .is_empty(),
            "no retry is promised on the attempt that has none left",
        );
    }

    /// A job dead-lettered without running fails its attempt: the span records
    /// the error its line files, and says why in the sentence its dead letter
    /// keeps — past the stall limit, sealed by a newer release, and encrypted
    /// with a key not held.
    #[tokio::test]
    async fn a_job_dead_lettered_unrun_says_why_on_its_span() {
        fn unreachable_handler(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { panic!("a job dead-lettered unrun never runs") })
        }

        for input in [
            Input::Stalled {
                deliveries: STALL_LIMIT + 1,
            },
            Input::Unread {
                unread: Unread::NewerRelease {
                    version: u64::from(crate::ENCRYPTED_WIRE_FORMAT_VERSION) + 1,
                },
                waited: Some(NEWER_RELEASE_PATIENCE),
            },
            Input::Unread {
                unread: Unread::UnknownKey {
                    key_id: "4bb06f8e4e3a7715".to_owned(),
                    held: Vec::new(),
                },
                waited: Some(NEWER_RELEASE_PATIENCE),
            },
        ] {
            let logs = LogCapture::install();
            let span =
                nest_rs_core::operation_span!(unit::JOB, &nest_rs_core::Correlation::minted(None));
            let outcome = run(
                method_of(unreachable_handler),
                input,
                context(),
                identity(1),
                None,
                false,
            )
            .instrument(span)
            .await;

            let AttemptOutcome::DeadLetter(dead_letter) = outcome else {
                panic!("a job no attempt ran is dead-lettered: {outcome:?}");
            };
            let span = logs.expect_span(TARGET, unit::JOB.name());
            assert_eq!(
                span.field("otel.status_code").as_deref(),
                Some("error"),
                "{:?}",
                span.fields
            );
            assert_eq!(
                span.field("otel.status_description"),
                Some(nest_rs_core::error_message(&dead_letter)),
                "{:?}",
                span.fields
            );
        }
    }

    #[tokio::test]
    async fn a_refused_envelope_never_reaches_the_handler() {
        fn unreachable_handler(_job: &Value, _context: HandlerContext) -> Handler<'_> {
            Box::pin(async { panic!("the handler must not run on a refused envelope") })
        }

        let logs = LogCapture::install();
        let result = run(
            method_of(unreachable_handler),
            Input::Refused(JobError::abort("unsupported job wire-format version 99")),
            context(),
            identity(1),
            None,
            false,
        )
        .await;
        assert!(matches!(result, AttemptOutcome::DeadLetter(_)));
        logs.expect_one(TARGET, "job dead-lettered: non-retryable failure");
    }
}
