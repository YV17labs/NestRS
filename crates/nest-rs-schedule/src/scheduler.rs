use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use async_trait::async_trait;
use croner::Cron;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use nest_rs_core::__private::{
    GlobalLayers, HandlerDeclaration, MetaLevels, RequestScopes, Site, SiteDeclaration, SiteLayers,
    Tail, caught_problem, declare_handler, declare_site, dispatch, is_unavailable,
    new_unit_context, settled,
};
use nest_rs_core::operation_log::{FiledOnce, Line, Unwinding};
use nest_rs_core::{
    Container, Correlation, Discovery, Edge, Failure, Handler, JobTimedOut, Outcome, Posture,
    ReachableProviders, Transport, Unanswered, UnitContext, inventory, within,
};
use nest_rs_database::__private::run_unit_bounded;
use nest_rs_database::{ExecutorScope, TransactionPolicy, Unhonoured, UnitOfWork, UnitSpec};
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use crate::{
    BACKEND_REMEDY, CronJobMeta, Occurrence, OccurrenceClaim, OccurrenceLock, Replicas, RunFn,
    ScheduleView, ScheduledMethod, Trigger,
};

/// The shortest time an occurrence stays claimed: past the skew between two
/// replicas' clocks, and past the following occurrence an overrunning replica
/// asks about ([`claim_hold`]).
pub(crate) const MIN_HOLD: Duration = Duration::from_secs(60);

/// How far two replicas' clocks may disagree: a replica reaching an occurrence
/// this close to its hold's end skips it rather than fire it a second time.
pub(crate) const MAX_SKEW: Duration = Duration::from_secs(10);

/// The most overrun occurrences one report asks the lock about, all at once;
/// past this many they are counted unchecked.
const CHECKED: u64 = 100;

/// The transport firing every reachable scheduled job. Triggers and the
/// occurrence lock are resolved at `configure`, so a bad value fails the boot.
pub struct Scheduler {
    jobs: Vec<Job>,
    container: Option<Container>,
    lock: Option<Arc<dyn OccurrenceLock>>,
}

enum Job {
    Interval {
        id: JobId,
        period: Duration,
        task: Task,
    },
    Timeout {
        id: JobId,
        delay: Duration,
        task: Task,
    },
    Cron {
        id: JobId,
        // Boxed because a parsed Cron is ~330 bytes (large_enum_variant).
        schedule: Box<Cron>,
        tz: Option<TimeZone>,
        task: Task,
    },
}

/// What one fire runs, how long it may last, how its data-layer work is
/// settled, how many replicas fire it, and the site its decorator declared.
#[derive(Clone, Copy)]
struct Task {
    run: RunFn,
    timeout: Duration,
    transaction: TransactionPolicy,
    replicas: Replicas,
    site: &'static Site,
}

/// The handler a job attached by hand as a [`CronJobMeta`] runs under: no
/// decorator declared its site, so it binds no layer of its own and declares
/// nothing, and the app's layers run around it.
static ATTACHED: Handler = declare_handler(HandlerDeclaration {
    unit: crate::unit::TICK,
    host: TypeId::of::<CronJobMeta>(),
    host_name: "CronJobMeta",
    host_type_name: std::any::type_name::<CronJobMeta>,
    method: "",
    address: "",
    posture: Posture::System,
    meta: MetaLevels::default,
});

/// The site of every job attached by hand.
static ATTACHED_SITE: Site = declare_site(
    &ATTACHED,
    SiteDeclaration {
        layers: SiteLayers::default,
        global: GlobalLayers::ALL,
        guard_stage: None,
        class_gate: None,
    },
);

/// A job, kept split so logs filter on the host or the method alone, and
/// the `key` that pins what it claims under.
#[derive(Clone, Copy)]
pub(crate) struct JobId {
    origin: &'static str,
    host: &'static str,
    method: &'static str,
    key: Option<&'static str>,
}

impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}::{}", self.host, self.method)
    }
}

impl JobId {
    /// What a job firing once claims its occurrences under, as levels: **its
    /// crate, its host struct and its method** — or the path its `key` pins.
    ///
    /// The crate, because the lock is shared by every app of a deployment while
    /// a boot sees one app's jobs; only the crate, because a refactor moves
    /// modules mid rolling deploy.
    fn levels(&self) -> Vec<&'static str> {
        match self.key {
            Some(key) => key.split("::").collect(),
            None => vec![crate_of(self.origin), self.host, self.method],
        }
    }

    /// The identity as a lock holds it — its levels, one `:`-separated level
    /// each: `features:NotificationsTasks:purge_expired`.
    ///
    /// Never the `::` form: inside the lock's `:`-delimited key it leaves an
    /// empty segment no operator can glob.
    fn identity(&self) -> String {
        self.levels().join(":")
    }

    /// The identity as `key = "…"` spells it — `features::NotificationsTasks::purge_expired`
    /// — which the boot line carries.
    pub(crate) fn key(&self) -> String {
        self.levels().join("::")
    }

    /// The token an occurrence is claimed under and asked about: one derivation,
    /// since the claim and the overrun check must agree exactly.
    fn occurrence(&self, instant_ms: u64) -> String {
        format!("{}:{instant_ms}", self.identity())
    }

    /// Why this job cannot be identified, if it cannot: a level of its identity
    /// that is empty or carries a `:`, whitespace or a control character.
    ///
    /// Otherwise two jobs could spell one token (`A:B` + `c`, `A` + `B:c`) and
    /// split one occurrence between them; a job attached by hand is held here to
    /// the shape `#[scheduled]` writes.
    fn levels_refusal(&self) -> Option<String> {
        let broken = |level: &str| !is_level(level);
        if self.origin.split("::").any(broken) {
            return Some(format!(
                "its origin `{}` is not a module path — `module_path!()` of the code declaring \
                 it, whose crate opens the key its occurrences are claimed under",
                self.origin
            ));
        }
        if let Some(key) = self.key {
            return (!is_key(key)).then(|| format!("{key:?} is not a job key: {KEY_RULE}"));
        }
        [("host", self.host), ("method", self.method)]
            .into_iter()
            .find(|(_, level)| broken(level))
            .map(|(part, level)| {
                format!(
                    "its {part} {level:?} is empty or carries a `:`, whitespace or a control \
                     character, and it is one level of the key its occurrences are claimed under"
                )
            })
    }
}

/// The crate `origin` — a `module_path!()` — was declared in: its first segment.
fn crate_of(origin: &str) -> &str {
    origin.split_once("::").map_or(origin, |(krate, _)| krate)
}

/// What a `key` is — the boot's copy of the rule `#[every]` and `#[cron]` check
/// their literal against; the suite holds both copies to one corpus.
fn is_key(value: &str) -> bool {
    value.split("::").all(is_level)
}

/// Whether `level` can be one level of an identity: non-empty, and free of `:`,
/// whitespace and control characters.
fn is_level(level: &str) -> bool {
    !level.is_empty()
        && !level
            .chars()
            .any(|c| c == ':' || c.is_whitespace() || c.is_control())
}

/// Why a string is not a key — the fact the decorator's refusal states too.
const KEY_RULE: &str = "it takes one or more levels joined by `::`, each non-empty and free of `:`, \
     whitespace and control characters — `:` separates the levels of the key a backend claims \
     under, and whitespace would reach a log field";

/// Why a job firing on every replica cannot carry a key — the decorator's fact
/// too.
const KEY_NEEDS_ONE: &str = "a key pins what a job firing once claims its occurrences under, and \
     this job fires on every replica and claims none — declare `replicas = \"one\"` beside it, or \
     remove the key";

impl Task {
    /// The task `meta` declares, run on `site`.
    fn of(meta: &CronJobMeta, site: &'static Site) -> Self {
        Self {
            run: meta.run,
            timeout: meta.timeout,
            transaction: meta.transaction,
            replicas: meta.replicas,
            site,
        }
    }
}

impl Job {
    fn id(&self) -> JobId {
        match self {
            Job::Interval { id, .. } | Job::Timeout { id, .. } | Job::Cron { id, .. } => *id,
        }
    }

    fn task(&self) -> Task {
        match self {
            Job::Interval { task, .. } | Job::Timeout { task, .. } | Job::Cron { task, .. } => {
                *task
            }
        }
    }
}

impl Scheduler {
    /// How long a tick still running when shutdown is asked for is given to
    /// finish before the scheduler stops it: the shutdown hooks' budget,
    /// [`SHUTDOWN_HOOKS_TIMEOUT`](nest_rs_core::SHUTDOWN_HOOKS_TIMEOUT).
    ///
    /// It runs *before* the hooks, so no tick runs through the shutdown hooks it
    /// may depend on. A tick still running at the bound is dropped where it
    /// waits, files its `schedule.tick` line `outcome = "cancelled"`, and is
    /// named in one `warn`; `serve` then waits
    /// [`SHUTDOWN_SETTLE_TIMEOUT`](nest_rs_core::SHUTDOWN_SETTLE_TIMEOUT) at most
    /// for it to unwind. What a dropped tick had not done stays undone.
    pub const SHUTDOWN_TIMEOUT: Duration = nest_rs_core::SHUTDOWN_HOOKS_TIMEOUT;

    /// An empty scheduler; jobs are added at `configure` from the inventory.
    pub fn new() -> Self {
        Self {
            jobs: Vec::new(),
            container: None,
            lock: None,
        }
    }

    fn resolve(meta: &Arc<CronJobMeta>, site: &'static Site) -> Result<Job> {
        let id = JobId {
            origin: meta.origin,
            host: meta.host,
            method: meta.method,
            key: meta.key,
        };
        if let Some(why) = id.levels_refusal() {
            anyhow::bail!("scheduled job `{id}` cannot be identified: {why}");
        }
        // The decorator refuses this at compile time; a job attached by hand is
        // held to the same rule here.
        if let (Some(key), Replicas::Each) = (meta.key, meta.replicas) {
            anyhow::bail!("scheduled job `{id}` pins `key = {key:?}`: {KEY_NEEDS_ONE}");
        }
        Ok(match meta.trigger {
            Trigger::Interval(period) => {
                // A zero period panics the interval timer, and a claimed tick is
                // keyed by its millisecond.
                if period.as_millis() == 0 {
                    anyhow::bail!(
                        "scheduled job `{id}` has an interval of {period:?} — an interval is at \
                         least one millisecond"
                    );
                }
                Job::Interval {
                    id,
                    period,
                    task: Task::of(meta, site),
                }
            }
            Trigger::Timeout(delay) => {
                if meta.replicas == Replicas::One {
                    anyhow::bail!(
                        "scheduled job `{id}` is a one-shot declaring `replicas = \"one\"` — it \
                         fires once after this process boots, so each replica's boot is its own \
                         event and there is no shared occurrence to claim"
                    );
                }
                Job::Timeout {
                    id,
                    delay,
                    task: Task::of(meta, site),
                }
            }
            Trigger::Cron { expr, tz } => {
                let schedule = Cron::from_str(expr).with_context(|| {
                    format!("cron job `{id}` has an invalid cron expression `{expr}`")
                })?;
                let tz = tz
                    .map(time_zone)
                    .transpose()
                    .map_err(|e| anyhow::anyhow!("cron job `{id}`: {e:#}"))?;
                Job::Cron {
                    id,
                    schedule: Box::new(schedule),
                    tz,
                    task: Task::of(meta, site),
                }
            }
        })
    }
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Transport for Scheduler {
    fn name() -> String {
        Edge::Schedule.as_str().to_owned()
    }

    async fn configure(&mut self, container: &Container) -> Result<()> {
        let discovery = Discovery::new(container);
        // Jobs attached by hand through `attach_meta::<…, CronJobMeta>`.
        let mut jobs: Vec<Job> = discovery
            .meta::<CronJobMeta>()
            .iter()
            .map(|d| Scheduler::resolve(&d.meta, &ATTACHED_SITE))
            .collect::<Result<Vec<_>>>()?;
        let reachable = ReachableProviders::of(container, "scheduled method")?;
        for entry in inventory::iter::<ScheduledMethod>() {
            if !reachable.reaches(entry.host_type_id()) {
                ::nest_rs_core::report_inert_host!(
                    target: crate::TARGET,
                    what: "scheduled method",
                    origin: entry.origin(),
                    host: entry.host_type_id(),
                    container: container,
                    host = entry.host(),
                    method = entry.method(),
                );
                continue;
            }
            let synthesized = Arc::new(CronJobMeta {
                origin: entry.origin(),
                host: entry.host(),
                method: entry.method(),
                trigger: entry.trigger(),
                run: entry.run(),
                timeout: entry.timeout(),
                transaction: entry.transaction(),
                replicas: entry.replicas(),
                key: entry.key(),
            });
            jobs.push(Scheduler::resolve(&synthesized, entry.site())?);
        }

        // Two jobs under one `Host::method` would file lines nobody can tell
        // apart.
        refuse_shared_names(&jobs.iter().map(Job::id).collect::<Vec<_>>())?;
        // Two jobs firing once under one identity would split its occurrences.
        refuse_shared_identities(
            &jobs
                .iter()
                .filter(|job| job.task().replicas == Replicas::One)
                .map(Job::id)
                .collect::<Vec<_>>(),
        )?;

        let lock = container.get_dyn::<dyn OccurrenceLock>();
        if lock.is_none() {
            let unclaimable: Vec<String> = jobs
                .iter()
                .filter(|job| job.task().replicas == Replicas::One)
                .map(|job| format!("`{}`", job.id()))
                .collect();
            if !unclaimable.is_empty() {
                anyhow::bail!(
                    "scheduled job(s) {} declare `replicas = \"one\"`, and no occurrence lock is \
                     bound to claim their occurrences. {BACKEND_REMEDY}",
                    unclaimable.join(", "),
                );
            }
        }

        // Composed once, from the final container, so a layer a job binds and
        // nothing provides fails the boot; every tick reads them back.
        for job in &jobs {
            job.task().site.chains(container)?;
        }
        self.jobs = jobs;
        self.lock = lock;
        for job in &self.jobs {
            let replicas = job.task().replicas;
            // Spelled as `key = "…"` takes it, so a rename copies the pin off the line.
            let key = (replicas == Replicas::One).then(|| job.id().key());
            let key = key.as_deref();
            let replicas = replicas.as_str();
            match job {
                Job::Interval { id, period, .. } => tracing::info!(
                    target: crate::TARGET,
                    host = id.host,
                    method = id.method,
                    trigger = "every",
                    interval_ms = period.as_millis() as u64,
                    replicas,
                    key,
                    "mounted",
                ),
                Job::Timeout { id, delay, .. } => tracing::info!(
                    target: crate::TARGET,
                    host = id.host,
                    method = id.method,
                    trigger = "after",
                    delay_ms = delay.as_millis() as u64,
                    replicas,
                    "mounted",
                ),
                Job::Cron { id, tz, .. } => tracing::info!(
                    target: crate::TARGET,
                    host = id.host,
                    method = id.method,
                    trigger = "cron",
                    timezone = tz.as_ref().and_then(TimeZone::iana_name).unwrap_or("UTC"),
                    tzdb = tz.as_ref().map(|_| jiff_tzdb::VERSION),
                    replicas,
                    key,
                    "mounted",
                ),
            }
        }
        self.container = Some(container.clone());
        Ok(())
    }

    async fn serve(self: Box<Self>, cancel: CancellationToken) -> Result<()> {
        #[expect(
            clippy::expect_used,
            reason = "the transport lifecycle runs configure before serve"
        )]
        let container = self
            .container
            .expect("Scheduler::configure must run before serve");
        // Idle until shutdown, so this transport doesn't race the app down when
        // it is the only one attached.
        if self.jobs.is_empty() {
            cancel.cancelled().await;
            return Ok(());
        }

        let runner = Runner {
            unit_of_work: container.get_dyn::<dyn UnitOfWork>(),
            scopes: RequestScopes::new(container),
            lock: self.lock,
        };

        let mut tasks = JoinSet::new();
        let mut spawned: HashMap<tokio::task::Id, JobId> = HashMap::new();
        for job in self.jobs {
            let id = job.id();
            let handle = tasks.spawn(nest_rs_core::panic::contain(run_job(
                job,
                runner.clone(),
                cancel.clone(),
            )));
            spawned.insert(handle.id(), id);
        }
        loop {
            tokio::select! {
                biased;
                () = cancel.cancelled() => break,
                joined = tasks.join_next_with_id() => match joined {
                    Some(joined) => loop_ended(joined, &mut spawned, false),
                    // Every loop panicked: idle rather than end the app.
                    None => {
                        cancel.cancelled().await;
                        return Ok(());
                    }
                },
            }
        }
        stop(tasks, spawned, Scheduler::SHUTDOWN_TIMEOUT).await;
        Ok(())
    }

    /// A running tick gets [`Scheduler::SHUTDOWN_TIMEOUT`], then the settle
    /// once it is stopped.
    fn stop_bound(&self) -> Duration {
        Self::SHUTDOWN_TIMEOUT + nest_rs_core::SHUTDOWN_SETTLE_TIMEOUT
    }
}

/// A job's loop, contained: it returns at shutdown, or with what it panicked with.
type Looped = std::result::Result<(), Box<dyn Any + Send>>;

/// Account for a loop that ended, and name it unless it ended the ordinary way.
///
/// A loop returns only at shutdown, so a panic it returns ended the job for
/// good. A cancelled task is its runtime going down or, once `stopping`, a tick
/// [`stop`] dropped at its bound; a panic raised as it was dropped is the
/// process hook's.
fn loop_ended(
    joined: std::result::Result<(tokio::task::Id, Looped), tokio::task::JoinError>,
    spawned: &mut HashMap<tokio::task::Id, JobId>,
    stopping: bool,
) {
    match joined {
        Ok((task, Ok(()))) => {
            spawned.remove(&task);
        }
        Ok((task, Err(payload))) => {
            let id = spawned.remove(&task);
            nest_rs_core::contained_panic!(
                target: crate::TARGET,
                payload.as_ref(),
                "scheduled job stopped: its schedule panicked, and the job will not run again",
                host = id.map(|id| id.host),
                method = id.map(|id| id.method),
            );
        }
        Err(cancelled) => {
            let id = spawned.remove(&cancelled.id());
            if !stopping {
                tracing::debug!(
                    target: crate::TARGET,
                    host = id.map(|id| id.host),
                    method = id.map(|id| id.method),
                    error = %nest_rs_core::error_message(&cancelled),
                    "scheduled job cancelled with its runtime",
                );
            }
        }
    }
}

/// Stop the scheduler once shutdown is asked for: no loop starts a tick from
/// here on, a tick already running gets `bound` —
/// [`Scheduler::SHUTDOWN_TIMEOUT`] — to finish, and one still running then is
/// stopped, dropped where it waits, and given
/// [`SHUTDOWN_SETTLE_TIMEOUT`](nest_rs_core::SHUTDOWN_SETTLE_TIMEOUT) to unwind.
/// Bounded either way, so `serve` returns within the two.
async fn stop(
    mut tasks: JoinSet<Looped>,
    mut spawned: HashMap<tokio::task::Id, JobId>,
    bound: Duration,
) {
    let deadline = Instant::now() + bound;
    while let Ok(Some(joined)) = tokio::time::timeout_at(deadline, tasks.join_next_with_id()).await
    {
        loop_ended(joined, &mut spawned, true);
    }
    if tasks.is_empty() {
        return;
    }
    tracing::warn!(
        target: crate::TARGET,
        jobs = running_jobs(&spawned).as_str(),
        running = tasks.len(),
        shutdown_timeout_ms = millis(bound),
        "scheduled ticks still running at the shutdown bound are stopped; each is dropped where it \
         waits and files its line cancelled",
    );
    tasks.abort_all();
    let settled = tokio::time::timeout(nest_rs_core::SHUTDOWN_SETTLE_TIMEOUT, async {
        while let Some(joined) = tasks.join_next_with_id().await {
            loop_ended(joined, &mut spawned, true);
        }
    })
    .await;
    if settled.is_err() {
        tracing::error!(
            target: crate::TARGET,
            jobs = running_jobs(&spawned).as_str(),
            still_running = tasks.len(),
            settle_timeout_ms = millis(nest_rs_core::SHUTDOWN_SETTLE_TIMEOUT),
            "stopped ticks did not unwind within their bound; they run on through the shutdown \
             hooks",
        );
        // Already aborted: detach, so this function's end is not one more wait
        // on a tick that blocks its thread.
        tasks.detach_all();
    }
}

/// The jobs whose loops still run, as `Host::method`, in a stable order.
fn running_jobs(spawned: &HashMap<tokio::task::Id, JobId>) -> String {
    let mut jobs: Vec<String> = spawned.values().map(JobId::to_string).collect();
    jobs.sort();
    jobs.join(", ")
}

/// Whole milliseconds, saturating — what a duration field on a line carries.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// What every job's loop fires through: the request scopes its ticks run
/// under, whose root its method resolves from, the binding its tick runs its
/// unit of work through, and the lock a job declared `replicas = "one"` claims
/// its occurrences with.
#[derive(Clone)]
struct Runner {
    scopes: RequestScopes,
    unit_of_work: Option<Arc<dyn UnitOfWork>>,
    lock: Option<Arc<dyn OccurrenceLock>>,
}

/// Run one job's loop, returning only once `token` is cancelled.
///
/// **Once `token` is cancelled, no occurrence starts**: every wait checks it
/// before the timer, and a lock call in flight is abandoned ([`bounded`]). A run
/// already started is not raced against the token; `serve` stops it past
/// [`Scheduler::SHUTDOWN_TIMEOUT`].
async fn run_job(job: Job, runner: Runner, token: CancellationToken) {
    let id = job.id();
    match job {
        Job::Interval { period, task, .. } if task.replicas == Replicas::Each => {
            let mut ticker = interval(period);
            ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
            // Drop the immediate first tick — semantics is "every N", not
            // "now, then every N".
            let mut previous = ticker.tick().await;
            loop {
                tokio::select! {
                    biased;
                    _ = token.cancelled() => break,
                    deadline = ticker.tick() => {
                        // The timer skips the ticks a long run overran; the gap
                        // between two deadlines counts them.
                        let skipped = ticks_skipped_between(previous, deadline, period);
                        if skipped > 0 {
                            let now_ms = epoch_millis(wall_clock());
                            let since_ms =
                                u64::try_from(previous.elapsed().as_millis()).unwrap_or(u64::MAX);
                            let overrun = Overrun {
                                first: Vec::new(),
                                count: skipped,
                                capped: false,
                            };
                            report_skipped(id, now_ms.saturating_sub(since_ms), now_ms, &overrun);
                        }
                        previous = deadline;
                        runner.fire(id, task, Correlation::minted(None), None).await;
                    }
                }
            }
        }
        Job::Interval { period, task, .. } => {
            let period_ms = u64::try_from(period.as_millis()).unwrap_or(u64::MAX);
            let hold = claim_hold(period);
            // The last instant this loop reached: at boot, the multiple of the
            // period at or before the clock, which is not due, so the first one
            // reached is the next.
            let mut last_ms = aligned_at_or_before(epoch_millis(wall_clock()), period_ms);
            loop {
                let wait = Duration::from_millis(
                    last_ms
                        .saturating_add(period_ms)
                        .saturating_sub(epoch_millis(wall_clock())),
                );
                tokio::select! {
                    biased;
                    _ = token.cancelled() => break,
                    _ = sleep(wait) => {}
                }
                // Chosen on the clock the timer woke to, as a cron job's is below.
                let now_ms = epoch_millis(wall_clock());
                let instant_ms = interval_reached(last_ms, now_ms, period_ms);
                let skipped = (instant_ms.saturating_sub(last_ms) / period_ms).saturating_sub(1);
                let claim = runner.claim_then_fire(id, task, instant_ms, hold, &token);
                if skipped > 0 {
                    let overrun = interval_overrun(last_ms, period_ms, skipped);
                    tokio::join!(
                        runner.report_overrun(
                            id,
                            last_ms,
                            now_ms,
                            overrun,
                            stale_at(instant_ms, hold),
                            &token,
                        ),
                        claim
                    );
                } else {
                    claim.await;
                }
                last_ms = instant_ms;
            }
        }
        Job::Timeout { delay, task, .. } => {
            tokio::select! {
                biased;
                _ = token.cancelled() => return,
                _ = sleep(delay) => runner.fire(id, task, Correlation::minted(None), None).await,
            }
            token.cancelled().await;
        }
        Job::Cron {
            schedule, tz, task, ..
        } => {
            let zone = tz.unwrap_or(TimeZone::UTC);
            // The last occurrence this loop reached: at boot, the clock, since no
            // occurrence before the boot is due.
            let mut last = wall_clock_timestamp();
            loop {
                let Some(target) = next_occurrence(&schedule, &zone, last) else {
                    tracing::warn!(
                        target: crate::TARGET,
                        host = id.host,
                        method = id.method,
                        "cron job has no future occurrence; it will not run again",
                    );
                    token.cancelled().await;
                    break;
                };
                let wait = Duration::try_from(target.duration_since(wall_clock_timestamp()))
                    .unwrap_or(Duration::ZERO);
                tokio::select! {
                    biased;
                    _ = token.cancelled() => break,
                    _ = sleep(wait) => {}
                }
                // Chosen on the clock the timer woke to: whatever held the loop, it
                // reaches the latest occurrence due, once, and names those before it.
                let now = wall_clock_timestamp();
                let (instant, overrun) = match cron_due(&schedule, &zone, last, now) {
                    CronDue::Latest(instant, overrun) => (Some(instant), overrun),
                    // A timer waking before the wall clock reached the occurrence
                    // it slept for fires that one all the same.
                    CronDue::NoneYet => (Some(target), Overrun::default()),
                    CronDue::PastCap(overrun) => (None, overrun),
                };
                // The instant reached and how long its claim holds, read off the
                // gap to the following occurrence ([`claim_hold`]).
                let reached = instant.map(|instant| {
                    let hold = next_occurrence(&schedule, &zone, instant)
                        .and_then(|following| {
                            Duration::try_from(following.duration_since(instant)).ok()
                        })
                        .map_or(MIN_HOLD, claim_hold);
                    (epoch_millis(instant.into()), hold)
                });
                let fire = async {
                    let Some((instant_ms, hold)) = reached else {
                        return;
                    };
                    match task.replicas {
                        Replicas::Each => {
                            runner.fire(id, task, Correlation::minted(None), None).await
                        }
                        Replicas::One => {
                            runner
                                .claim_then_fire(id, task, instant_ms, hold, &token)
                                .await
                        }
                    }
                };
                if overrun.count > 0 {
                    let from_ms = epoch_millis(last.into());
                    let now_ms = epoch_millis(now.into());
                    match task.replicas {
                        Replicas::Each => {
                            report_skipped(id, from_ms, now_ms, &overrun);
                            fire.await;
                        }
                        Replicas::One => {
                            // Bounded by the occurrence it runs beside — past the
                            // cap there is none, and an occurrence reached now at the
                            // shortest hold stands in for it.
                            let stale = reached.map_or(stale_at(now_ms, MIN_HOLD), |(ms, hold)| {
                                stale_at(ms, hold)
                            });
                            tokio::join!(
                                runner.report_overrun(id, from_ms, now_ms, overrun, stale, &token),
                                fire
                            );
                        }
                    }
                } else {
                    fire.await;
                }
                last = instant.unwrap_or(now);
            }
        }
    }
}

/// How long the claim on an occurrence holds, `gap` being the time to the job's
/// following occurrence: **twice the gap**, and never less than [`MIN_HOLD`].
///
/// A replica overrunning an occurrence asks the lock about it once the following
/// one is due, a gap later at the earliest, so a hold of one gap would have
/// expired by then.
fn claim_hold(gap: Duration) -> Duration {
    gap.saturating_mul(2).max(MIN_HOLD)
}

/// The latest multiple of `period_ms` at or before `at_ms`: aligned on the epoch,
/// so replicas booted apart reach the same instants and keys.
fn aligned_at_or_before(at_ms: u64, period_ms: u64) -> u64 {
    at_ms - at_ms % period_ms
}

/// The occurrence of an interval a loop reaches on waking at `now_ms`: the latest
/// multiple of `period_ms` due by then, or else the one after `last_ms` (a timer
/// waking a hair early), and never `last_ms` again.
fn interval_reached(last_ms: u64, now_ms: u64, period_ms: u64) -> u64 {
    last_ms
        .saturating_add(period_ms)
        .max(aligned_at_or_before(now_ms, period_ms))
}

/// The ticks a timer skipping missed ticks moved past between two ticks it handed
/// back: their deadlines stand one period apart per tick, fired or not.
fn ticks_skipped_between(previous: Instant, deadline: Instant, period: Duration) -> u64 {
    let periods =
        deadline.saturating_duration_since(previous).as_nanos() / period.as_nanos().max(1);
    u64::try_from(periods).unwrap_or(u64::MAX).saturating_sub(1)
}

/// The wall clock the schedule picks its instants on: the system clock, moved by
/// however far tokio's clock stands from the monotonic one, so a paused test
/// runtime advances it.
fn wall_clock() -> SystemTime {
    let wall = SystemTime::now();
    let tokio = Instant::now().into_std();
    let monotonic = std::time::Instant::now();
    match tokio.checked_duration_since(monotonic) {
        Some(ahead) => wall + ahead,
        None => wall - monotonic.duration_since(tokio),
    }
}

/// [`wall_clock`], as the instant a cron schedule is walked from. A clock outside
/// the years jiff spans stands at its end, past every occurrence.
fn wall_clock_timestamp() -> Timestamp {
    Timestamp::try_from(wall_clock()).unwrap_or(Timestamp::MAX)
}

fn epoch_millis(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

/// What follows a `tz` name the zone database does not hold.
const UNKNOWN_ZONE: &str = "is not a zone of the IANA time zone database bundled with jiff — it \
     takes an `Area/Location` identifier (e.g. \"Europe/Paris\", \"America/New_York\", \"UTC\")";

/// The zone `name` names in the database bundled with jiff, the one
/// `#[cron(tz)]` was checked against.
fn time_zone(name: &str) -> Result<TimeZone> {
    let Some((canonical, tzif)) = jiff_tzdb::get(name) else {
        anyhow::bail!("{name:?} {UNKNOWN_ZONE}");
    };
    TimeZone::tzif(canonical, tzif)
        .with_context(|| format!("the database's entry for {canonical:?} does not read"))
}

/// The first occurrence strictly after `after`, read on `zone`'s calendar; `None`
/// if the schedule has none.
fn next_occurrence(schedule: &Cron, zone: &TimeZone, after: Timestamp) -> Option<Timestamp> {
    schedule
        .find_next_occurrence(&after.to_zoned(zone.clone()), false)
        .ok()
        .map(|next| next.timestamp())
}

/// The occurrences a slow claim or run overran: the instants of the first
/// [`CHECKED`] — what a job firing once asks the lock about — how many there
/// were, and whether counting them stopped at its cap.
#[derive(Default)]
struct Overrun {
    first: Vec<u64>,
    count: u64,
    capped: bool,
}

/// The `count` occurrences of an interval after `instant_ms`, `period_ms` apart.
fn interval_overrun(instant_ms: u64, period_ms: u64, count: u64) -> Overrun {
    Overrun {
        first: (1..=count.min(CHECKED))
            .map(|n| instant_ms.saturating_add(n.saturating_mul(period_ms)))
            .collect(),
        count,
        capped: false,
    }
}

/// What a cron loop reaches on waking.
enum CronDue {
    /// The latest occurrence due by the clock, and those before it the loop
    /// moves past.
    Latest(Timestamp, Overrun),
    /// None is due: the timer woke before the wall clock reached the occurrence
    /// it slept for.
    NoneYet,
    /// More fell due than a walk counts: none of them fires late, and every one
    /// is moved past.
    PastCap(Overrun),
}

/// Walk the occurrences of `schedule` after `last`, up to and including `now`,
/// with the forward search the loop's sleep uses, counting those before the
/// latest up to a cap.
///
/// croner names the end of a spring-forward gap as an occurrence in either
/// direction, so a job whose time falls inside the gap fires once at its end.
fn cron_due(schedule: &Cron, zone: &TimeZone, last: Timestamp, now: Timestamp) -> CronDue {
    const CAP: u64 = 10_000;
    let mut overrun = Overrun::default();
    let mut latest: Option<Timestamp> = None;
    let mut cursor = last;
    while let Some(next) = next_occurrence(schedule, zone, cursor).filter(|next| *next <= now) {
        if let Some(passed) = latest {
            if overrun.count == CAP {
                overrun.capped = true;
                return CronDue::PastCap(overrun);
            }
            if overrun.count < CHECKED {
                overrun.first.push(epoch_millis(passed.into()));
            }
            overrun.count += 1;
        }
        latest = Some(next);
        cursor = next;
    }
    match latest {
        Some(latest) => CronDue::Latest(latest, overrun),
        None => CronDue::NoneYet,
    }
}

/// How late a replica reaching the occurrence at `instant_ms` at `now_ms` is,
/// once that is within [`MAX_SKEW`] of the `hold_ms` a peer's claim lasts, or
/// past it — from where the replica can no longer tell whether the occurrence
/// fired, its own clock possibly behind the peer's. `None` while a claim can
/// still be answered by the key.
fn reached_after_hold(now_ms: u64, instant_ms: u64, hold_ms: u64) -> Option<u64> {
    let late_ms = now_ms.saturating_sub(instant_ms);
    let skew_ms = u64::try_from(MAX_SKEW.as_millis()).unwrap_or(u64::MAX);
    (late_ms >= hold_ms.saturating_sub(skew_ms)).then_some(late_ms)
}

/// When the occurrence at `instant_ms`, claimed for `hold`, goes **stale**: the
/// instant from which [`reached_after_hold`] skips it, since a peer's claim on it
/// may be forgotten by then. It also bounds every lock call on the occurrence:
/// a later answer could not be acted on.
fn stale_at(instant_ms: u64, hold: Duration) -> u64 {
    let hold_ms = u64::try_from(hold.as_millis()).unwrap_or(u64::MAX);
    let skew_ms = u64::try_from(MAX_SKEW.as_millis()).unwrap_or(u64::MAX);
    instant_ms.saturating_add(hold_ms.saturating_sub(skew_ms))
}

/// How long a lock call may still be awaited: from the wall clock now to
/// `stale_at_ms`, and nothing once it has passed.
fn left_until(stale_at_ms: u64) -> Duration {
    Duration::from_millis(stale_at_ms.saturating_sub(epoch_millis(wall_clock())))
}

/// What a lock call came to when it was awaited no longer than its budget, and
/// no longer than its loop ran.
enum Bounded<T> {
    /// It answered within its budget — or panicked, and this is the payload.
    Answered(std::thread::Result<T>),
    /// Its occurrence went stale first: an answer could no longer be acted on.
    Stale,
    /// Shutdown was asked for first: the loop waiting on it is being torn down.
    Cancelled,
}

/// Await `call` — a claim, or a question about a claim — for `budget` and no
/// longer, and not past `cancel`, through `nest_rs_core::within`, which
/// contains a panic the way every call into a lock is contained.
///
/// **Cancellation is checked first**, so no occurrence starts after shutdown
/// began; the budget alone can be most of a day for a daily cron.
///
/// A caller wraps the lock's call in an `async` block, so a lock panicking
/// before it hands back its future is contained too.
async fn bounded<T>(
    budget: Duration,
    cancel: &CancellationToken,
    call: impl std::future::Future<Output = T>,
) -> Bounded<T> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Bounded::Cancelled,
        answered = within(budget, call) => match answered {
            Ok(answer) => Bounded::Answered(Ok(answer)),
            Err(Unanswered::Panicked(payload)) => Bounded::Answered(Err(payload)),
            Err(_) => Bounded::Stale,
        },
    }
}

/// Say that the occurrences a job firing on every replica overran were skipped:
/// they were this replica's own, so no lock is asked about them.
fn report_skipped(id: JobId, from_ms: u64, now_ms: u64, overrun: &Overrun) {
    tracing::warn!(
        target: crate::TARGET,
        host = id.host,
        method = id.method,
        occurrence = from_ms,
        skipped = overrun.count,
        capped = overrun.capped.then_some(true),
        overrun_ms = now_ms.saturating_sub(from_ms),
        "occurrences skipped: they fell due while the previous one was claimed or run",
    );
}

/// Refuse two jobs sharing one `Host::method`, naming where each was
/// declared.
///
/// About the reader of the logs, not the lock: that is
/// [`refuse_shared_identities`].
fn refuse_shared_names(ids: &[JobId]) -> Result<()> {
    let mut by_name: std::collections::BTreeMap<String, Vec<&'static str>> =
        std::collections::BTreeMap::new();
    for id in ids {
        by_name.entry(id.to_string()).or_default().push(id.origin);
    }
    let shared: Vec<String> = by_name
        .into_iter()
        .filter(|(_, declared)| declared.len() > 1)
        .map(|(name, mut declared)| {
            // Several jobs at one site share its path: named once, and counted.
            declared.sort_unstable();
            let sites: Vec<String> = declared
                .chunk_by(|a, b| a == b)
                .map(|jobs| {
                    let times = match jobs.len() {
                        1 => "once".to_owned(),
                        2 => "twice".to_owned(),
                        n => format!("{n} times"),
                    };
                    format!("{times} in {}", jobs[0])
                })
                .collect();
            format!("`{name}` (declared {})", sites.join(" and "))
        })
        .collect();
    if shared.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "scheduled jobs share one name: {}. `host` and `method` are what a job's lines carry \
         and are filtered by, so two jobs under one name cannot be told apart in them: rename \
         one host, or fold the two methods into one",
        shared.join(", "),
    )
}

/// Refuse two jobs firing once under one identity, naming the identity and each
/// job by its name.
///
/// Only a `key` can bring two together; two apps' jobs pinning one key are one
/// job by design.
fn refuse_shared_identities(ids: &[JobId]) -> Result<()> {
    let mut by_identity: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for id in ids {
        by_identity
            .entry(id.key())
            .or_default()
            .push(format!("`{id}` (declared in {})", id.origin));
    }
    let shared: Vec<String> = by_identity
        .into_iter()
        .filter(|(_, jobs)| jobs.len() > 1)
        .map(|(key, jobs)| format!("`{key}` by {}", jobs.join(" and ")))
        .collect();
    if shared.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "scheduled jobs firing once claim under one identity: {}. Each occurrence would fire \
         one of them only: give each its own `key`, or remove the one pinning the other's identity",
        shared.join(", "),
    )
}

/// A tick's `schedule.tick` line: with the outcome its run settled on, or —
/// dropped before it settled — `cancelled`.
struct TickLine {
    id: JobId,
    replicas: Replicas,
    occurrence: Option<u64>,
    started: std::time::Instant,
    span: tracing::Span,
}

impl TickLine {
    /// The run's own panics are caught before the line is filed, so one
    /// unwinding through it is the scheduler's.
    fn open(
        id: JobId,
        replicas: Replicas,
        occurrence: Option<u64>,
        span: tracing::Span,
    ) -> FiledOnce<Self> {
        FiledOnce::new(
            Self {
                id,
                replicas,
                occurrence,
                started: std::time::Instant::now(),
                span,
            },
            Unwinding::Own,
        )
    }
}

impl Line for TickLine {
    fn file(&mut self, outcome: &'static str) {
        nest_rs_core::operation_line!(
            crate::unit::TICK,
            span: &self.span,
            outcome: outcome,
            started: self.started,
            host = self.id.host,
            method = self.id.method,
            replicas = self.replicas.as_str(),
            occurrence = self.occurrence,
        );
    }
}

impl Runner {
    /// Fire the occurrence at `instant_ms` only if this replica claims it.
    ///
    /// The claim holds the occurrence, never the job
    /// (`.claude/decisions/schedule-run-lease.md`). Fail closed: a claim that errors, is reached or answered within
    /// [`MAX_SKEW`] of its hold's end, is unanswered when the occurrence goes
    /// stale ([`stale_at`]) or when `cancel` fires skips the occurrence; a claim
    /// answered before shutdown fires.
    async fn claim_then_fire(
        &self,
        id: JobId,
        task: Task,
        instant_ms: u64,
        hold: Duration,
        cancel: &CancellationToken,
    ) {
        let hold_ms = u64::try_from(hold.as_millis()).unwrap_or(u64::MAX);
        if let Some(late_ms) = reached_after_hold(epoch_millis(wall_clock()), instant_ms, hold_ms) {
            tracing::warn!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                occurrence = instant_ms,
                late_ms,
                hold_ms,
                max_skew_ms = MAX_SKEW.as_millis() as u64,
                "occurrence skipped: reached too near its hold's end, when a peer's claim may \
                 already be forgotten, so firing it could fire it twice",
            );
            return;
        }
        // Minted here rather than at the fire, so the claim records the trace of
        // the run it leads to.
        let correlation = Correlation::minted(None);
        let occurrence = Occurrence {
            token: id.occurrence(instant_ms),
            hold,
            run: correlation.trace_id().to_string(),
        };
        let budget = left_until(stale_at(instant_ms, hold));
        let sent = Instant::now();
        let claimed = match &self.lock {
            Some(lock) => {
                match bounded(budget, cancel, async { lock.claim(&occurrence).await }).await {
                    Bounded::Answered(Ok(claimed)) => claimed,
                    Bounded::Stale => {
                        tracing::warn!(
                            target: crate::TARGET,
                            host = id.host,
                            method = id.method,
                            occurrence = instant_ms,
                            waited_ms = u64::try_from(budget.as_millis()).unwrap_or(u64::MAX),
                            hold_ms,
                            "occurrence skipped: its lock did not answer the claim before the \
                             occurrence went stale",
                        );
                        return;
                    }
                    Bounded::Cancelled => {
                        tracing::warn!(
                            target: crate::TARGET,
                            host = id.host,
                            method = id.method,
                            occurrence = instant_ms,
                            waited_ms =
                                u64::try_from(sent.elapsed().as_millis()).unwrap_or(u64::MAX),
                            "occurrence skipped: shutdown was asked for before its lock \
                             answered the claim",
                        );
                        return;
                    }
                    Bounded::Answered(Err(payload)) => {
                        nest_rs_core::contained_panic!(
                            target: crate::TARGET,
                            &*payload,
                            "occurrence skipped: its lock panicked while claiming it",
                            host = id.host,
                            method = id.method,
                            occurrence = instant_ms,
                        );
                        return;
                    }
                }
            }
            None => Err(crate::OccurrenceLockError::new(
                "no occurrence lock is bound",
            )),
        };
        match claimed {
            Ok(OccurrenceClaim::Claimed) => {
                // Judged again on the clock after the answer, which can come a
                // connect budget after the check above.
                if let Some(late_ms) =
                    reached_after_hold(epoch_millis(wall_clock()), instant_ms, hold_ms)
                {
                    tracing::warn!(
                        target: crate::TARGET,
                        host = id.host,
                        method = id.method,
                        occurrence = instant_ms,
                        late_ms,
                        hold_ms,
                        max_skew_ms = MAX_SKEW.as_millis() as u64,
                        "occurrence skipped: its claim was answered too near its hold's end, when a \
                         peer's claim may already be forgotten, so firing it could fire it twice",
                    );
                    return;
                }
                self.fire(id, task, correlation, Some(instant_ms)).await
            }
            Ok(OccurrenceClaim::ClaimedElsewhere) => tracing::debug!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                occurrence = instant_ms,
                "occurrence claimed by another replica",
            ),
            Err(error) => tracing::warn!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                occurrence = instant_ms,
                error = %nest_rs_core::error_message(&error),
                "occurrence skipped: its lock could not be claimed",
            ),
        }
    }

    /// Say what a slow claim or run overran on a job firing once, from the
    /// occurrence at `from_ms`.
    ///
    /// A peer may have fired them, so the lock is asked about the first
    /// [`CHECKED`]; only those nobody claimed, or the lock could not answer by
    /// `stale_at_ms` or `cancel`, are reported skipped at `warn`.
    async fn report_overrun(
        &self,
        id: JobId,
        from_ms: u64,
        now_ms: u64,
        overrun: Overrun,
        stale_at_ms: u64,
        cancel: &CancellationToken,
    ) {
        let overrun_ms = now_ms.saturating_sub(from_ms);
        let capped = overrun.capped.then_some(true);
        // Unreachable: `configure` refuses a once-job with no lock.
        let Some(lock) = &self.lock else {
            report_skipped(id, from_ms, now_ms, &overrun);
            return;
        };
        let budget = left_until(stale_at_ms);
        let sent = Instant::now();
        let ask = |instant: &u64| {
            let occurrence = id.occurrence(*instant);
            async move { bounded(budget, cancel, async { lock.claimed(&occurrence).await }).await }
        };
        let answers = futures_util::future::join_all(overrun.first.iter().map(ask)).await;
        let abandoned = answers
            .iter()
            .filter(|answer| matches!(answer, Bounded::Stale))
            .count() as u64;
        if abandoned > 0 {
            tracing::warn!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                occurrence = from_ms,
                abandoned,
                waited_ms = u64::try_from(budget.as_millis()).unwrap_or(u64::MAX),
                "occurrence lock did not answer whether an overrun occurrence was claimed before \
                 the occurrence reached went stale",
            );
        }
        // Apart from the stale ones: a quiet lock and a leaving replica are two
        // things to act on.
        let abandoned = answers
            .iter()
            .filter(|answer| matches!(answer, Bounded::Cancelled))
            .count() as u64;
        if abandoned > 0 {
            tracing::warn!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                occurrence = from_ms,
                abandoned,
                waited_ms = u64::try_from(sent.elapsed().as_millis()).unwrap_or(u64::MAX),
                "occurrence lock had not answered whether an overrun occurrence was claimed when \
                 shutdown was asked for",
            );
        }
        if let Some(payload) = answers.iter().find_map(|answer| match answer {
            Bounded::Answered(Err(payload)) => Some(payload),
            _ => None,
        }) {
            nest_rs_core::contained_panic!(
                target: crate::TARGET,
                &**payload,
                "occurrence lock panicked answering whether an overrun occurrence was claimed",
                host = id.host,
                method = id.method,
                occurrence = from_ms,
            );
        }
        // `unanswered` says how many, never why.
        if let Some(error) = answers.iter().find_map(|answer| match answer {
            Bounded::Answered(Ok(Err(error))) => Some(error),
            _ => None,
        }) {
            tracing::warn!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                occurrence = from_ms,
                error = %nest_rs_core::error_message(error),
                "occurrence lock could not answer whether an overrun occurrence was claimed",
            );
        }
        let checked = answers.len() as u64;
        let claimed_elsewhere = answers
            .iter()
            .filter(|answer| matches!(answer, Bounded::Answered(Ok(Ok(true)))))
            .count() as u64;
        let unanswered = answers
            .iter()
            .filter(|answer| !matches!(answer, Bounded::Answered(Ok(Ok(_)))))
            .count() as u64;
        let skipped = checked - claimed_elsewhere - unanswered;
        let unchecked = overrun.count.saturating_sub(checked);
        if skipped == 0 && unanswered == 0 && unchecked == 0 {
            tracing::debug!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                occurrence = from_ms,
                overrun = overrun.count,
                overrun_ms,
                "occurrences overrun on this replica, each claimed by another",
            );
            return;
        }
        tracing::warn!(
            target: crate::TARGET,
            host = id.host,
            method = id.method,
            occurrence = from_ms,
            skipped,
            claimed_elsewhere,
            unanswered,
            unchecked,
            capped,
            overrun_ms,
            "occurrences skipped: they fell due while the previous one was claimed or run",
        );
    }

    /// Fire one tick under `correlation`; `occurrence` is the instant a job firing
    /// once claimed, `None` for a job firing on every replica.
    async fn fire(&self, id: JobId, task: Task, correlation: Correlation, occurrence: Option<u64>) {
        let span = nest_rs_core::operation_span!(
            crate::unit::TICK,
            &correlation,
            host = id.host,
            method = id.method,
            occurrence,
        );
        let scope = self.scopes.open();
        // Opened outside the run: a tick stopped at the shutdown bound is dropped
        // with this future, and the line's `Drop` says so.
        let line = TickLine::open(id, task.replicas, occurrence, span.clone());
        nest_rs_core::with_request_scope(
            Some(scope),
            correlation,
            self.fire_inner(id, task, occurrence, line),
        )
        .instrument(span)
        .await
    }

    async fn fire_inner(
        &self,
        id: JobId,
        task: Task,
        occurrence: Option<u64>,
        line: FiledOnce<TickLine>,
    ) {
        let chains = match task.site.chains(self.scopes.root()) {
            Ok(chains) => chains,
            Err(refused) => {
                let said = refused.to_string();
                nest_rs_core::operation_log::record_cause(&tracing::Span::current(), &said);
                line.file(nest_rs_core::operation_log::ERROR);
                tracing::error!(
                    target: crate::TARGET,
                    host = id.host,
                    method = id.method,
                    error = %said,
                    "scheduled job failed",
                );
                return;
            }
        };
        let timeout = task.timeout;
        let deadline = Instant::now() + timeout;
        let occurred = occurrence.map(|ms| UNIX_EPOCH + Duration::from_millis(ms));
        let mut view = ScheduleView::new(id, occurred, task.replicas);
        let mut tail = TickTail {
            run: task.run,
            container: self.scopes.root(),
            ran: false,
        };
        // A panic would otherwise end this job's schedule while the process
        // reports healthy; the run starts inside the catch too. A replica runs
        // one occurrence at a time, so a call that never answers would skip
        // every later one for as long as the process lives.
        let outcome = nest_rs_core::panic::contain(run_unit_bounded(
            self.unit_of_work.as_ref(),
            UnitSpec::new(crate::unit::TICK, ExecutorScope::Job, task.transaction),
            deadline,
            async {
                let mut cx = new_unit_context(task.site.handler(), &mut view, None, Some(deadline));
                dispatch(&mut cx, &chains, &mut tail).await
            },
            Result::is_ok,
            // A transaction that could not settle wrote nothing: a failed tick.
            // Its retryability is reported, not acted on: a schedule has no budget.
            |why| Err(Failure::from(why)),
            move || Err(Failure::from(JobTimedOut::new(timeout))),
        ))
        .await;
        let said = match &outcome {
            Ok(Ok(_)) => None,
            Ok(Err(failure)) => Some(nest_rs_core::error_message(failure.error())),
            Err(panic) => Some(nest_rs_core::panic::panic_message(panic.as_ref())),
        };
        if let Some(said) = &said {
            nest_rs_core::operation_log::record_cause(&tracing::Span::current(), said);
        }
        line.file(match &outcome {
            Ok(Ok(_)) => nest_rs_core::operation_log::OK,
            Ok(Err(_)) => nest_rs_core::operation_log::ERROR,
            Err(_) => nest_rs_core::operation_log::PANIC,
        });
        let said = said.unwrap_or_default();
        match outcome {
            Ok(Ok(_)) if !tail.ran => tracing::debug!(
                target: crate::TARGET,
                host = id.host,
                method = id.method,
                "scheduled job skipped by a layer",
            ),
            Ok(Ok(_)) => {}
            // A failure a layer skipped, or said was the client's (a `4xx`), is one
            // the app expected; a `5xx` it said is still the server's, at `error`.
            Ok(Err(failure))
                if failure.is_answered()
                    || caught_problem(&failure)
                        .is_some_and(|problem| !problem.is_server_error()) =>
            {
                tracing::warn!(
                    target: crate::TARGET,
                    host = id.host,
                    method = id.method,
                    error = %said,
                    "scheduled job failed; a layer answered it",
                );
            }
            // A `503` is what the tick runs on unable to serve it in time — its
            // policy's refusal, every occurrence while a breaker stays open —
            // filed as every edge files one.
            Ok(Err(failure)) if is_unavailable(&failure) => {
                tracing::warn!(
                    target: crate::TARGET,
                    host = id.host,
                    method = id.method,
                    error = %said,
                    "scheduled job failed; unavailable",
                );
            }
            Ok(Err(failure)) => {
                tracing::error!(
                    target: crate::TARGET,
                    host = id.host,
                    method = id.method,
                    error = %said,
                    retryable = failure
                        .find::<Unhonoured>()
                        .map(|why| why.retryable)
                        .or_else(|| failure.find::<JobTimedOut>().map(|_| true)),
                    "scheduled job failed",
                );
            }
            Err(panic) => {
                nest_rs_core::contained_panic!(
                    target: crate::TARGET,
                    panic.as_ref(),
                    "scheduled job panicked; the schedule continues",
                    host = id.host,
                    method = id.method,
                    // `panic.as_ref()`, never `&panic`: the box is itself `Any`, so every
                    // downcast inside `panic_message` would miss.
                );
            }
        }
    }
}

/// The last step of a tick's pipeline: the job's own run, called once.
struct TickTail<'a> {
    run: RunFn,
    container: &'a Container,
    ran: bool,
}

impl Tail for TickTail<'_> {
    async fn call(&mut self, _: &mut UnitContext<'_>) -> Outcome {
        self.ran = true;
        (self.run)(self.container)
            .await
            .map(|()| settled())
            .map_err(Failure::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_scheduler_over_a_container_no_app_sealed_is_refused_naming_its_reader() {
        let by_hand = Container::builder().build().expect("the container builds");

        let Err(refused) = Scheduler::new().configure(&by_hand).await else {
            panic!("an ungated discovery is refused, never served whole");
        };

        let ungated = refused
            .downcast_ref::<nest_rs_core::UngatedDiscoveryError>()
            .unwrap_or_else(|| panic!("not the ungated refusal: {refused:#}"));
        assert_eq!(ungated.reader, "scheduled method");
    }

    /// A tick blocking its thread never yields to be dropped, so it is left after
    /// the settle bound. It blocks until the test lets it go, after `stop`
    /// returned: whatever the machine's load, `stop` left a tick still running.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[expect(
        clippy::let_underscore_must_use,
        reason = "the test's receiver may already be gone"
    )]
    async fn a_stopped_tick_that_blocks_its_thread_is_named_at_error_and_left() {
        let logs = nest_rs_testing::LogCapture::install();
        let mut tasks = JoinSet::new();
        let mut spawned = HashMap::new();
        let (started, blocked) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (unblocked, let_go) = std::sync::mpsc::channel();
        let handle = tasks.spawn(nest_rs_core::panic::contain(async move {
            let _ = started.send(());
            // Bounded only so a `stop` that waited on the tick fails the test
            // rather than hang it.
            let _ = unblocked.send(held.recv_timeout(Duration::from_secs(60)).is_ok());
        }));
        spawned.insert(
            handle.id(),
            JobId {
                origin: module_path!(),
                host: "BlockingHost",
                method: "blocks",
                key: None,
            },
        );
        blocked.recv().expect("the tick started");

        let asked = Instant::now();
        stop(tasks, spawned, Duration::from_millis(50)).await;
        let took = asked.elapsed();
        let _ = release.send(());

        assert_eq!(
            let_go.recv().ok(),
            Some(true),
            "stop returned while the tick still blocked, and the test let it go",
        );
        assert!(
            took >= Duration::from_millis(50) + nest_rs_core::SHUTDOWN_SETTLE_TIMEOUT,
            "stop waited out its two bounds before leaving the tick: {took:?}",
        );
        let stopped = logs.expect_one(
            crate::TARGET,
            "scheduled ticks still running at the shutdown bound are stopped; each is dropped \
             where it waits and files its line cancelled",
        );
        assert_eq!(
            stopped.field("jobs").as_deref(),
            Some("BlockingHost::blocks")
        );
        let stuck = logs.expect_one(
            crate::TARGET,
            "stopped ticks did not unwind within their bound; they run on through the shutdown \
             hooks",
        );
        assert_eq!(stuck.level, "error");
        assert_eq!(stuck.field("jobs").as_deref(), Some("BlockingHost::blocks"));
        assert_eq!(stuck.field("still_running").as_deref(), Some("1"));
    }

    /// Two replicas booted at different moments must reach the same instants,
    /// or they compute different keys for one occurrence and both fire it.
    #[test]
    fn an_aligned_instant_is_the_latest_multiple_of_the_period_whenever_it_is_asked() {
        assert_eq!(aligned_at_or_before(0, 1_000), 0);
        assert_eq!(aligned_at_or_before(999, 1_000), 0);
        assert_eq!(aligned_at_or_before(1_000, 1_000), 1_000);
        let booted_early = aligned_at_or_before(1_789_000_000_123, 5_000);
        let booted_later = aligned_at_or_before(1_789_000_003_999, 5_000);
        assert_eq!(booted_early, 1_789_000_000_000);
        assert_eq!(booted_early, booted_later);
    }

    #[test]
    fn a_reached_interval_occurrence_saturates_rather_than_wrapping() {
        assert_eq!(interval_reached(u64::MAX, u64::MAX, 1), u64::MAX);
    }

    #[test]
    fn an_occurrence_reached_near_its_holds_end_is_stale_and_one_before_is_not() {
        let hold_ms = 60_000;
        assert_eq!(reached_after_hold(1_000, 1_000, hold_ms), None, "on time");
        assert_eq!(
            reached_after_hold(50_999, 1_000, hold_ms),
            None,
            "late, but further from the hold's end than two clocks may disagree",
        );
        assert_eq!(
            reached_after_hold(51_000, 1_000, hold_ms),
            Some(50_000),
            "within the clock skew of the hold's end: the peer's key may be gone",
        );
        assert_eq!(
            reached_after_hold(66_000, 1_000, hold_ms),
            Some(65_000),
            "and every later wake, by how late",
        );
        assert_eq!(
            reached_after_hold(500, 1_000, hold_ms),
            None,
            "a timer waking early is not late",
        );
    }

    #[tokio::test]
    async fn a_lock_panicking_as_it_answers_an_overrun_is_named_once_and_counted_unanswered() {
        struct PanicsAnswering;
        #[async_trait]
        impl OccurrenceLock for PanicsAnswering {
            async fn claim(
                &self,
                _occurrence: &Occurrence,
            ) -> Result<OccurrenceClaim, crate::OccurrenceLockError> {
                Ok(OccurrenceClaim::Claimed)
            }

            async fn claimed(&self, _occurrence: &str) -> Result<bool, crate::OccurrenceLockError> {
                panic!("the lock store's client panicked")
            }
        }

        let logs = nest_rs_testing::LogCapture::install();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(PanicsAnswering)),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "OverrunTasks",
            method: "sweep",
            key: None,
        };
        let stale = stale_at(epoch_millis(wall_clock()), MIN_HOLD);
        runner
            .report_overrun(
                id,
                0,
                1_000,
                interval_overrun(0, 100, 3),
                stale,
                &CancellationToken::new(),
            )
            .await;

        let panicked = logs.find(
            crate::TARGET,
            "occurrence lock panicked answering whether an overrun occurrence was claimed",
        );
        assert_eq!(panicked.len(), 1, "named once: {:#?}", logs.events());
        assert_eq!(panicked[0].level, "error");
        assert_eq!(
            panicked[0].field(nest_rs_core::panic::FIELD).as_deref(),
            Some("the lock store's client panicked")
        );
        let skipped = logs.expect_one(
            crate::TARGET,
            "occurrences skipped: they fell due while the previous one was claimed or run",
        );
        assert_eq!(skipped.field("unanswered").as_deref(), Some("3"));
        assert_eq!(skipped.field("skipped").as_deref(), Some("0"));
    }

    #[tokio::test]
    async fn a_claim_reached_after_its_hold_skips_the_occurrence_and_says_so() {
        struct Granting;
        #[async_trait]
        impl OccurrenceLock for Granting {
            async fn claim(
                &self,
                _occurrence: &Occurrence,
            ) -> Result<OccurrenceClaim, crate::OccurrenceLockError> {
                Ok(OccurrenceClaim::Claimed)
            }

            async fn claimed(&self, _occurrence: &str) -> Result<bool, crate::OccurrenceLockError> {
                Ok(false)
            }
        }
        static RAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn run(
            _: &Container,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async {
                RAN.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            })
        }

        let logs = nest_rs_testing::LogCapture::install();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(Granting)),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "StalledTasks",
            method: "sweep",
            key: None,
        };
        let task = Task {
            run,
            timeout: nest_rs_core::JOB_TIMEOUT,
            transaction: TransactionPolicy::Pool,
            replicas: Replicas::One,
            site: &ATTACHED_SITE,
        };
        let instant_ms = epoch_millis(wall_clock()) - 61_000;

        runner
            .claim_then_fire(id, task, instant_ms, MIN_HOLD, &CancellationToken::new())
            .await;

        assert!(
            !RAN.load(std::sync::atomic::Ordering::SeqCst),
            "the occurrence is not fired"
        );
        let skipped = logs.expect_one(
            crate::TARGET,
            "occurrence skipped: reached too near its hold's end, when a peer's claim may \
             already be forgotten, so firing it could fire it twice",
        );
        assert_eq!(skipped.level, "warn");
        assert_eq!(skipped.field("host").as_deref(), Some("StalledTasks"));
        assert_eq!(
            skipped.field("occurrence").as_deref(),
            Some(instant_ms.to_string().as_str())
        );
        assert!(
            skipped
                .field("late_ms")
                .is_some_and(|late| late.parse::<u64>().is_ok_and(|ms| ms >= 61_000)),
            "{skipped:?}"
        );
        assert_eq!(skipped.field("hold_ms").as_deref(), Some("60000"));
        assert_eq!(skipped.field("max_skew_ms").as_deref(), Some("10000"));
    }

    /// The following occurrence is what bounds a cron hold, and it has to be
    /// strictly later than the one being claimed.
    #[test]
    fn the_next_occurrence_is_strictly_after_the_instant_asked_about() {
        let every_second = Cron::from_str("* * * * * *").expect("parses");
        let at: Timestamp = "2026-03-11T14:23:45Z".parse().expect("parses");
        let next = next_occurrence(&every_second, &TimeZone::UTC, at).expect("has one");
        assert_eq!(next, "2026-03-11T14:23:46Z".parse::<Timestamp>().unwrap());
    }

    /// Morocco moved to permanent UTC on 2026-09-20 (tzdata 2026c), British
    /// Columbia to permanent -07 from 2026-11-01 (2026b).
    #[test]
    fn a_cron_falls_on_its_zones_current_rules() {
        let at = |instant: &str| instant.parse::<Timestamp>().expect("parses");
        let nine = Cron::from_str("0 0 9 * * *").expect("parses");
        for (zone, after, nine_there) in [
            (
                "Africa/Casablanca",
                "2026-10-01T00:00:00Z",
                "2026-10-01T09:00:00Z",
            ),
            (
                "America/Vancouver",
                "2026-12-01T00:00:00Z",
                "2026-12-01T16:00:00Z",
            ),
        ] {
            let tz = time_zone(zone).expect("held");
            assert_eq!(
                next_occurrence(&nine, &tz, at(after)),
                Some(at(nine_there)),
                "{zone}"
            );
        }
    }

    fn idle(
        _: &Container,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }

    fn cron_in(tz: &'static str) -> Arc<CronJobMeta> {
        Arc::new(CronJobMeta {
            origin: "features::tasks",
            host: "ReportTasks",
            method: "send",
            trigger: Trigger::Cron {
                expr: "0 0 9 * * *",
                tz: Some(tz),
            },
            run: idle,
            timeout: nest_rs_core::JOB_TIMEOUT,
            transaction: TransactionPolicy::Pool,
            replicas: Replicas::Each,
            key: None,
        })
    }

    /// The boot's copy of the decorator's `tz` rule, run over one corpus: the
    /// decorator's check is `jiff_tzdb::get`, its refusal `invalid_time_zone`.
    #[test]
    fn the_decorators_copy_of_the_zone_rule_agrees_with_the_boots() {
        const CORPUS: [&str; 10] = [
            "UTC",
            "Europe/Paris",
            "America/Vancouver",
            "US/Eastern",
            "Etc/GMT+5",
            "europe/paris",
            "Europe/Pariz",
            "Paris",
            "",
            "Mars/Olympus_Mons",
        ];
        for name in CORPUS {
            let boot = Scheduler::resolve(&cron_in(name), &ATTACHED_SITE);
            assert_eq!(
                boot.is_ok(),
                jiff_tzdb::get(name).is_some(),
                "the two copies disagree on {name:?}"
            );
            if let Err(refusal) = boot {
                let compile = nest_rs_codegen::__private::invalid_time_zone(name);
                let fact = compile
                    .strip_prefix("#[cron] `tz`: ")
                    .expect("the decorator's refusal opens with its site");
                assert_eq!(
                    refusal.to_string(),
                    format!("cron job `ReportTasks::send`: {fact}")
                );
            }
        }
    }

    /// The double blocks its thread to stand for a stall: the answer is ready the
    /// first time the bound polls it, as it is when a stalled process resumes.
    #[tokio::test]
    async fn a_claim_answered_too_near_its_holds_end_is_not_fired() {
        struct GrantingAfterAStall;
        #[async_trait]
        impl OccurrenceLock for GrantingAfterAStall {
            async fn claim(
                &self,
                _occurrence: &Occurrence,
            ) -> Result<OccurrenceClaim, crate::OccurrenceLockError> {
                std::thread::sleep(Duration::from_millis(1_200));
                Ok(OccurrenceClaim::Claimed)
            }

            async fn claimed(&self, _occurrence: &str) -> Result<bool, crate::OccurrenceLockError> {
                Ok(false)
            }
        }
        static RAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn run(
            _: &Container,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async {
                RAN.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            })
        }

        let logs = nest_rs_testing::LogCapture::install();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(GrantingAfterAStall)),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "SlowTasks",
            method: "sweep",
            key: None,
        };
        let task = Task {
            run,
            timeout: nest_rs_core::JOB_TIMEOUT,
            transaction: TransactionPolicy::Pool,
            replicas: Replicas::One,
            site: &ATTACHED_SITE,
        };
        // Late, but further from the hold's end than two clocks may disagree —
        // until the claim is answered.
        let instant_ms = epoch_millis(wall_clock()) - 49_000;

        runner
            .claim_then_fire(id, task, instant_ms, MIN_HOLD, &CancellationToken::new())
            .await;

        assert!(
            !RAN.load(std::sync::atomic::Ordering::SeqCst),
            "the occurrence is not fired"
        );
        logs.expect_none(
            crate::TARGET,
            "occurrence skipped: reached too near its hold's end, when a peer's claim may \
             already be forgotten, so firing it could fire it twice",
        );
        let skipped = logs.expect_one(
            crate::TARGET,
            "occurrence skipped: its claim was answered too near its hold's end, when a peer's \
             claim may already be forgotten, so firing it could fire it twice",
        );
        assert_eq!(skipped.level, "warn");
        assert!(
            skipped
                .field("late_ms")
                .is_some_and(|late| late.parse::<u64>().is_ok_and(|ms| ms >= 50_000)),
            "{skipped:?}"
        );
    }

    /// One threshold, so a call is never abandoned while its answer could still
    /// be acted on, nor awaited once it could not.
    #[test]
    fn an_occurrence_goes_stale_exactly_where_reaching_it_is_judged_too_late() {
        let instant_ms = 1_000;
        let stale = stale_at(instant_ms, MIN_HOLD);
        assert_eq!(
            stale, 51_000,
            "the hold, less the clock skew two replicas may carry"
        );
        assert_eq!(reached_after_hold(stale - 1, instant_ms, 60_000), None);
        assert_eq!(reached_after_hold(stale, instant_ms, 60_000), Some(50_000));
        assert_eq!(
            stale_at(u64::MAX - 1, MIN_HOLD),
            u64::MAX,
            "saturates rather than wrapping"
        );
    }

    /// A lock whose calls never answer — a backend holding every command, a
    /// network dropping them without a reset — and whose every call is counted.
    struct NeverAnswering {
        claims: std::sync::atomic::AtomicUsize,
    }

    #[async_trait]
    impl OccurrenceLock for NeverAnswering {
        async fn claim(
            &self,
            _occurrence: &Occurrence,
        ) -> Result<OccurrenceClaim, crate::OccurrenceLockError> {
            self.claims
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::future::pending().await
        }

        async fn claimed(&self, _occurrence: &str) -> Result<bool, crate::OccurrenceLockError> {
            std::future::pending().await
        }
    }

    /// A lock written without `#[async_trait]` can panic before it hands back a
    /// future.
    #[tokio::test]
    async fn a_lock_panicking_before_it_hands_back_a_future_is_contained() {
        struct PanicsWhenCalled;
        impl OccurrenceLock for PanicsWhenCalled {
            fn claim<'a, 'b, 'c>(
                &'a self,
                _occurrence: &'b Occurrence,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<
                            Output = Result<OccurrenceClaim, crate::OccurrenceLockError>,
                        > + Send
                        + 'c,
                >,
            >
            where
                'a: 'c,
                'b: 'c,
            {
                panic!("the lock panicked before handing back its claim")
            }

            fn claimed<'a, 'b, 'c>(
                &'a self,
                _occurrence: &'b str,
            ) -> std::pin::Pin<
                Box<
                    dyn std::future::Future<Output = Result<bool, crate::OccurrenceLockError>>
                        + Send
                        + 'c,
                >,
            >
            where
                'a: 'c,
                'b: 'c,
            {
                panic!("the lock panicked before handing back its answer")
            }
        }
        let logs = nest_rs_testing::LogCapture::install();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(PanicsWhenCalled)),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "EagerTasks",
            method: "sweep",
            key: None,
        };
        let task = Task {
            run: idle,
            timeout: nest_rs_core::JOB_TIMEOUT,
            transaction: TransactionPolicy::Pool,
            replicas: Replicas::One,
            site: &ATTACHED_SITE,
        };
        let now_ms = epoch_millis(wall_clock());

        runner
            .claim_then_fire(id, task, now_ms, MIN_HOLD, &CancellationToken::new())
            .await;
        runner
            .report_overrun(
                id,
                0,
                1_000,
                interval_overrun(0, 100, 2),
                stale_at(now_ms, MIN_HOLD),
                &CancellationToken::new(),
            )
            .await;

        let claiming = logs.expect_one(
            crate::TARGET,
            "occurrence skipped: its lock panicked while claiming it",
        );
        assert_eq!(
            claiming.field(nest_rs_core::panic::FIELD).as_deref(),
            Some("the lock panicked before handing back its claim")
        );
        let answering = logs.expect_one(
            crate::TARGET,
            "occurrence lock panicked answering whether an overrun occurrence was claimed",
        );
        assert_eq!(
            answering.field(nest_rs_core::panic::FIELD).as_deref(),
            Some("the lock panicked before handing back its answer")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_claim_the_lock_never_answers_is_abandoned_once_its_occurrence_is_stale() {
        static RAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn run(
            _: &Container,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async {
                RAN.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            })
        }

        let logs = nest_rs_testing::LogCapture::install();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(NeverAnswering {
                claims: std::sync::atomic::AtomicUsize::new(0),
            })),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "HungTasks",
            method: "sweep",
            key: None,
        };
        let task = Task {
            run,
            timeout: nest_rs_core::JOB_TIMEOUT,
            transaction: TransactionPolicy::Pool,
            replicas: Replicas::One,
            site: &ATTACHED_SITE,
        };
        let instant_ms = epoch_millis(wall_clock());

        runner
            .claim_then_fire(id, task, instant_ms, MIN_HOLD, &CancellationToken::new())
            .await;

        assert!(
            !RAN.load(std::sync::atomic::Ordering::SeqCst),
            "the occurrence is not fired"
        );
        let skipped = logs.expect_one(
            crate::TARGET,
            "occurrence skipped: its lock did not answer the claim before the occurrence went \
             stale",
        );
        assert_eq!(skipped.level, "warn");
        assert_eq!(skipped.field("host").as_deref(), Some("HungTasks"));
        assert_eq!(skipped.field("method").as_deref(), Some("sweep"));
        assert_eq!(
            skipped.field("occurrence").as_deref(),
            Some(instant_ms.to_string().as_str())
        );
        assert!(
            skipped.field("waited_ms").is_some_and(|waited| waited
                .parse::<u64>()
                .is_ok_and(|ms| ms > 40_000 && ms <= 50_000)),
            "waited until the hold less the skew: {skipped:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_overrun_question_the_lock_never_answers_is_abandoned_and_counted_unanswered() {
        let logs = nest_rs_testing::LogCapture::install();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(NeverAnswering {
                claims: std::sync::atomic::AtomicUsize::new(0),
            })),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "HungTasks",
            method: "sweep",
            key: None,
        };
        let now_ms = epoch_millis(wall_clock());
        let stale = stale_at(now_ms, MIN_HOLD);

        runner
            .report_overrun(
                id,
                0,
                1_000,
                interval_overrun(0, 100, 3),
                stale,
                &CancellationToken::new(),
            )
            .await;

        let abandoned = logs.expect_one(
            crate::TARGET,
            "occurrence lock did not answer whether an overrun occurrence was claimed before the \
             occurrence reached went stale",
        );
        assert_eq!(abandoned.level, "warn");
        assert_eq!(abandoned.field("host").as_deref(), Some("HungTasks"));
        assert_eq!(abandoned.field("occurrence").as_deref(), Some("0"));
        assert_eq!(abandoned.field("abandoned").as_deref(), Some("3"));
        let skipped = logs.expect_one(
            crate::TARGET,
            "occurrences skipped: they fell due while the previous one was claimed or run",
        );
        assert_eq!(skipped.field("unanswered").as_deref(), Some("3"));
        assert_eq!(skipped.field("skipped").as_deref(), Some("0"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_lock_that_never_answers_stops_no_schedule() {
        let logs = nest_rs_testing::LogCapture::install();
        let lock = Arc::new(NeverAnswering {
            claims: std::sync::atomic::AtomicUsize::new(0),
        });
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::clone(&lock) as Arc<dyn OccurrenceLock>),
        };
        let job = Job::Interval {
            id: JobId {
                origin: "features::tasks",
                host: "HungTasks",
                method: "sweep",
                key: None,
            },
            period: Duration::from_millis(100),
            task: Task {
                run: idle,
                timeout: nest_rs_core::JOB_TIMEOUT,
                transaction: TransactionPolicy::Pool,
                replicas: Replicas::One,
                site: &ATTACHED_SITE,
            },
        };
        let token = CancellationToken::new();
        let looping = tokio::spawn(run_job(job, runner, token.clone()));

        let deadline = Instant::now() + Duration::from_secs(3_600);
        while lock.claims.load(std::sync::atomic::Ordering::SeqCst) < 3 {
            assert!(
                Instant::now() < deadline,
                "the loop claimed {} occurrences in an hour of a lock that never answers",
                lock.claims.load(std::sync::atomic::Ordering::SeqCst),
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        token.cancel();
        looping.await.expect("the loop ends at shutdown");

        assert!(
            logs.find(
                crate::TARGET,
                "occurrence skipped: its lock did not answer the claim before the occurrence \
                 went stale",
            )
            .len()
                >= 2,
            "each abandoned claim is named: {:#?}",
            logs.events()
        );
    }

    /// The answer and the shutdown are ready in one poll; cancellation is
    /// checked first.
    #[tokio::test]
    async fn a_claim_answered_as_shutdown_is_asked_for_is_abandoned_and_not_fired() {
        struct GrantingAtShutdown {
            shutdown: CancellationToken,
        }
        #[async_trait]
        impl OccurrenceLock for GrantingAtShutdown {
            async fn claim(
                &self,
                _occurrence: &Occurrence,
            ) -> Result<OccurrenceClaim, crate::OccurrenceLockError> {
                self.shutdown.cancelled().await;
                Ok(OccurrenceClaim::Claimed)
            }

            async fn claimed(&self, _occurrence: &str) -> Result<bool, crate::OccurrenceLockError> {
                Ok(false)
            }
        }
        static RAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn run(
            _: &Container,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
            Box::pin(async {
                RAN.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            })
        }

        let logs = nest_rs_testing::LogCapture::install();
        let shutdown = CancellationToken::new();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(GrantingAtShutdown {
                shutdown: shutdown.clone(),
            })),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "LeavingTasks",
            method: "sweep",
            key: None,
        };
        let task = Task {
            run,
            timeout: nest_rs_core::JOB_TIMEOUT,
            transaction: TransactionPolicy::Pool,
            replicas: Replicas::One,
            site: &ATTACHED_SITE,
        };
        let instant_ms = epoch_millis(wall_clock());

        let claiming = runner.claim_then_fire(id, task, instant_ms, MIN_HOLD, &shutdown);
        let asking = async {
            tokio::task::yield_now().await;
            shutdown.cancel();
        };
        tokio::join!(claiming, asking);

        assert!(
            !RAN.load(std::sync::atomic::Ordering::SeqCst),
            "nothing fires once shutdown is asked for"
        );
        let abandoned = logs.expect_one(
            crate::TARGET,
            "occurrence skipped: shutdown was asked for before its lock answered the claim",
        );
        assert_eq!(abandoned.level, "warn");
        assert_eq!(abandoned.field("host").as_deref(), Some("LeavingTasks"));
        assert_eq!(abandoned.field("method").as_deref(), Some("sweep"));
        assert_eq!(
            abandoned.field("occurrence").as_deref(),
            Some(instant_ms.to_string().as_str())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn overrun_questions_in_flight_at_shutdown_are_abandoned_at_once() {
        let logs = nest_rs_testing::LogCapture::install();
        let runner = Runner {
            scopes: RequestScopes::new(Container::builder().build().expect("the container builds")),
            unit_of_work: None,
            lock: Some(Arc::new(NeverAnswering {
                claims: std::sync::atomic::AtomicUsize::new(0),
            })),
        };
        let id = JobId {
            origin: "features::tasks",
            host: "HungTasks",
            method: "sweep",
            key: None,
        };
        let stale = stale_at(epoch_millis(wall_clock()), MIN_HOLD);
        let shutdown = CancellationToken::new();
        const ASKED_AFTER: Duration = Duration::from_secs(1);

        let started = Instant::now();
        let reporting =
            runner.report_overrun(id, 0, 1_000, interval_overrun(0, 100, 3), stale, &shutdown);
        let asking = async {
            sleep(ASKED_AFTER).await;
            shutdown.cancel();
        };
        tokio::join!(reporting, asking);

        assert_eq!(
            started.elapsed(),
            ASKED_AFTER,
            "the report ends when shutdown is asked for, not when the occurrence goes stale"
        );
        let abandoned = logs.expect_one(
            crate::TARGET,
            "occurrence lock had not answered whether an overrun occurrence was claimed when \
             shutdown was asked for",
        );
        assert_eq!(abandoned.level, "warn");
        assert_eq!(abandoned.field("host").as_deref(), Some("HungTasks"));
        assert_eq!(abandoned.field("occurrence").as_deref(), Some("0"));
        assert_eq!(abandoned.field("abandoned").as_deref(), Some("3"));
        assert_eq!(abandoned.field("waited_ms").as_deref(), Some("1000"));
        logs.expect_none(
            crate::TARGET,
            "occurrence lock did not answer whether an overrun occurrence was claimed before the \
             occurrence reached went stale",
        );
        let skipped = logs.expect_one(
            crate::TARGET,
            "occurrences skipped: they fell due while the previous one was claimed or run",
        );
        assert_eq!(skipped.field("unanswered").as_deref(), Some("3"));
    }

    #[test]
    fn the_ticks_skipped_between_two_deadlines_are_the_periods_between_them_less_one() {
        let period = Duration::from_millis(200);
        let start = Instant::now();
        assert_eq!(ticks_skipped_between(start, start + period, period), 0);
        assert_eq!(ticks_skipped_between(start, start + period * 3, period), 2);
        assert_eq!(ticks_skipped_between(start, start, period), 0);
    }

    #[test]
    fn an_interval_reaches_the_latest_occurrence_due_by_the_clock_it_woke_to() {
        let period_ms = 200;
        assert_eq!(interval_reached(1_000, 1_200, period_ms), 1_200, "on time");
        assert_eq!(
            interval_reached(1_000, 1_250, period_ms),
            1_200,
            "one due: reached late",
        );
        assert_eq!(
            interval_reached(1_000, 1_750, period_ms),
            1_600,
            "several due: the latest of them",
        );
        assert_eq!(
            interval_reached(1_000, 1_150, period_ms),
            1_200,
            "a timer waking a hair early: the one it slept for",
        );
        assert_eq!(
            interval_reached(1_000, 999, period_ms),
            1_200,
            "a clock behind the last one reached never reaches it again",
        );
    }

    #[test]
    fn a_cron_reaches_the_latest_occurrence_due_by_the_clock_it_woke_to() {
        let at = |instant: &str| instant.parse::<Timestamp>().expect("parses");
        let ms = |instant: &str| epoch_millis(at(instant).into());
        let zone = |name: &str| time_zone(name).expect("held");
        let reach = |expression: &str, tz: TimeZone, last: &str, now: &str| {
            let schedule = Cron::from_str(expression).expect("parses");
            match cron_due(&schedule, &tz, at(last), at(now)) {
                CronDue::Latest(instant, overrun) => Some((instant, overrun.first)),
                CronDue::NoneYet => None,
                CronDue::PastCap(_) => panic!("under the cap"),
            }
        };
        let every_minute = "0 * * * * *";
        assert_eq!(
            reach(
                every_minute,
                TimeZone::UTC,
                "2026-03-11T12:01:00Z",
                "2026-03-11T12:02:06Z"
            ),
            Some((at("2026-03-11T12:02:00Z"), vec![])),
            "one due: reached late",
        );
        assert_eq!(
            reach(
                every_minute,
                TimeZone::UTC,
                "2026-03-11T12:01:00Z",
                "2026-03-11T12:04:30Z"
            ),
            Some((
                at("2026-03-11T12:04:00Z"),
                vec![ms("2026-03-11T12:02:00Z"), ms("2026-03-11T12:03:00Z")],
            )),
            "several due: the latest of them, and the two before it moved past",
        );
        assert_eq!(
            reach(
                every_minute,
                TimeZone::UTC,
                "2026-03-11T12:02:00Z",
                "2026-03-11T12:02:59Z"
            ),
            None,
            "none due yet",
        );
        assert_eq!(
            reach(
                "0 0 9 * * *",
                zone("Europe/Paris"),
                "2026-03-10T08:00:00Z",
                "2026-03-11T08:30:00Z",
            ),
            Some((at("2026-03-11T08:00:00Z"), vec![])),
            "the occurrence due is the zone's nine o'clock",
        );
        // A time the spring-forward gap leaves alone — London skips 01:00 to 01:59
        // local, so 02:30 BST exists and is 01:30 UTC — is simply still ahead at
        // 02:10 BST.
        assert_eq!(
            reach(
                "0 30 2 * * *",
                zone("Europe/London"),
                "2026-03-28T02:30:00Z",
                "2026-03-29T01:10:00Z",
            ),
            None,
            "at 02:10 BST on the day clocks go forward, that day's 02:30 is still ahead",
        );
        // Fails the day croner changes its answer for a time the gap swallows,
        // when the limit can come off the schedule page.
        assert_eq!(
            reach(
                "0 30 1 * * *",
                zone("Europe/London"),
                "2026-03-28T01:30:00Z",
                "2026-03-29T02:00:00Z",
            ),
            Some((at("2026-03-29T01:00:00Z"), vec![])),
            "the gap's end is what croner names for a time the gap swallowed",
        );
    }

    #[test]
    fn a_cron_overrun_is_counted_up_to_its_cap_and_past_it_none_fires_late() {
        let every_second = Cron::from_str("* * * * * *").expect("parses");
        let after: Timestamp = "2026-03-11T00:00:00Z".parse().expect("parses");
        let seconds = jiff::SignedDuration::from_secs;
        let CronDue::Latest(latest, within) = cron_due(
            &every_second,
            &TimeZone::UTC,
            after,
            after + seconds(10_001),
        ) else {
            panic!("ten thousand overrun is within the cap");
        };
        assert_eq!(latest, after + seconds(10_001));
        assert_eq!(
            (within.count, within.capped, within.first.len()),
            (10_000, false, 100)
        );
        let CronDue::PastCap(past) = cron_due(
            &every_second,
            &TimeZone::UTC,
            after,
            after + seconds(10_002),
        ) else {
            panic!("ten thousand and one overrun is past the cap");
        };
        assert_eq!((past.count, past.capped), (10_000, true));
    }

    #[test]
    fn jobs_sharing_a_name_are_named_by_site_and_counted() {
        let job = |origin, method| JobId {
            origin,
            host: "Tasks",
            method,
            key: None,
        };
        let refusal = refuse_shared_names(&[
            job("features::billing", "sweep"),
            job("features::audit", "sweep"),
            job("features::audit", "sweep"),
            job("features::health", "heartbeat"),
        ])
        .expect_err("one name, three jobs")
        .to_string();
        assert!(
            refusal.contains(
                "`Tasks::sweep` (declared twice in features::audit and once in features::billing)"
            ),
            "{refusal}"
        );
        assert!(!refusal.contains("Tasks::heartbeat"), "{refusal}");
    }

    #[test]
    fn a_jobs_identity_is_its_crate_its_type_and_its_method() {
        let api = JobId {
            origin: "api::maintenance::schedule::tasks",
            host: "MaintenanceTasks",
            method: "sweep",
            key: None,
        };
        assert_eq!(api.identity(), "api:MaintenanceTasks:sweep");
        assert_eq!(api.key(), "api::MaintenanceTasks::sweep");
        assert_eq!(
            api.occurrence(1_789_000_000_000),
            "api:MaintenanceTasks:sweep:1789000000000"
        );
        let worker = JobId {
            origin: "worker::maintenance::schedule::tasks",
            ..api
        };
        assert_ne!(
            api.occurrence(1_789_000_000_000),
            worker.occurrence(1_789_000_000_000),
            "two apps' same-named jobs in their own crates claim apart"
        );
        for moved in ["api", "api::tasks", "api::housekeeping::schedule::tasks"] {
            assert_eq!(
                JobId {
                    origin: moved,
                    ..api
                }
                .occurrence(1_789_000_000_000),
                api.occurrence(1_789_000_000_000),
                "moving the job to `{moved}` inside its crate keeps it one job"
            );
        }
    }

    #[test]
    fn a_key_pins_the_identity_the_job_had_before_a_rename() {
        let before = JobId {
            origin: "billing::schedule::tasks",
            host: "InvoiceTasks",
            method: "close_day",
            key: None,
        };
        let renamed = JobId {
            origin: "ledger::schedule::tasks",
            host: "LedgerTasks",
            method: "close",
            key: None,
        };
        assert_ne!(
            renamed.identity(),
            before.identity(),
            "a rename is a new job"
        );
        let pinned = JobId {
            key: Some("billing::InvoiceTasks::close_day"),
            ..renamed
        };
        assert_eq!(pinned.identity(), before.identity());
        assert_eq!(
            pinned.occurrence(1_789_000_000_000),
            before.occurrence(1_789_000_000_000)
        );
        assert_eq!(
            JobId {
                key: Some("nightly_close"),
                ..renamed
            }
            .identity(),
            "nightly_close",
            "a key is any path, one level included"
        );
    }

    #[test]
    fn a_level_that_is_empty_or_carries_a_colon_cannot_identify_a_job() {
        let job = |origin, host, method, key| JobId {
            origin,
            host,
            method,
            key,
        };
        assert!(
            job("features::tasks", "Tasks", "sweep", None)
                .levels_refusal()
                .is_none()
        );
        assert!(
            job("attached_metadata", "Tasks", "sweep", None)
                .levels_refusal()
                .is_none(),
            "a level is any non-empty string without a `:`, whitespace or a control character"
        );
        assert!(
            job("features::tasks", "Tasks", "sweep", Some("billing::close"))
                .levels_refusal()
                .is_none()
        );
        for broken in [
            job("features::tasks", "A:B", "c", None),
            job("features::tasks", "A", "B:c", None),
            job("features::tasks", "", "c", None),
            job("features:tasks", "A", "c", None),
            job("features::", "A", "c", None),
            job("", "A", "c", None),
            job("attached metadata", "A", "c", None),
            job("features::tasks", "A b", "c", None),
            job("features::tasks", "A", "c\n", None),
            job("features::tasks", "A", "c", Some("")),
            job("features::tasks", "A", "c", Some("billing::")),
            job("features::tasks", "A", "c", Some("billing:::close")),
            job("features::tasks", "A", "c", Some("billing:close")),
        ] {
            assert!(
                broken.levels_refusal().is_some(),
                "`{}` from `{}` is refused",
                broken.identity(),
                broken.origin
            );
        }
    }

    #[test]
    fn jobs_firing_once_under_one_identity_are_refused_naming_each() {
        let pinning = JobId {
            origin: "features::billing::schedule::tasks",
            host: "LedgerTasks",
            method: "close",
            key: Some("features::InvoiceTasks::close_day"),
        };
        let deriving = JobId {
            origin: "features::invoices::schedule::tasks",
            host: "InvoiceTasks",
            method: "close_day",
            key: None,
        };
        let refusal = refuse_shared_identities(&[pinning, deriving])
            .expect_err("one identity, two jobs")
            .to_string();
        assert!(
            refusal.contains(
                "`features::InvoiceTasks::close_day` by `LedgerTasks::close` (declared in \
                 features::billing::schedule::tasks) and `InvoiceTasks::close_day` (declared in \
                 features::invoices::schedule::tasks)"
            ),
            "{refusal}"
        );
        assert!(refuse_shared_identities(&[pinning]).is_ok());
    }

    #[test]
    fn a_claim_outlives_the_occurrence_after_the_one_it_holds() {
        for gap in [
            Duration::from_millis(1),
            Duration::from_secs(1),
            Duration::from_secs(59),
            Duration::from_secs(60),
            Duration::from_secs(3_600),
            Duration::from_secs(86_400),
        ] {
            let hold = claim_hold(gap);
            assert!(hold >= MIN_HOLD, "{gap:?}: never under the floor");
            assert!(
                hold >= gap * 2,
                "{gap:?}: held {hold:?}, lapsing before the occurrence two gaps on"
            );
        }
        assert_eq!(claim_hold(Duration::MAX), Duration::MAX, "saturates");
    }

    /// The net a binding holds its budget under is the wait an on-time claim
    /// gets at the shortest hold, and no claim's hold gives it less.
    #[test]
    fn the_lock_timeout_is_the_shortest_wait_an_on_time_claim_gets() {
        let net_ms = u64::try_from(crate::LOCK_TIMEOUT.as_millis()).expect("fits");
        let instant_ms = 1_789_002_000_000;
        assert_eq!(stale_at(instant_ms, MIN_HOLD) - instant_ms, net_ms);
        for gap in [
            Duration::from_millis(1),
            Duration::from_secs(60),
            Duration::from_secs(86_400),
        ] {
            assert!(
                stale_at(instant_ms, claim_hold(gap)) - instant_ms >= net_ms,
                "{gap:?}"
            );
        }
    }

    #[test]
    fn an_attached_job_s_host_is_its_cron_job_meta() {
        assert_eq!(
            nest_rs_core::__private::host_type_name(&ATTACHED),
            std::any::type_name::<CronJobMeta>()
        );
    }
}
