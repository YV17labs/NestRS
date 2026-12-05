//! A scheduled job declared `replicas = "one"` fires once per occurrence across
//! the replicas of an app, against Postgres — through the occurrence lock
//! `SeaOrmScheduleModule` binds — and what the binding refuses at boot.
//!
//! Every app here is the documented wiring — `ScheduleModule`,
//! `SeaOrmScheduleModule` and a `#[scheduled]` host — booted headless, with
//! its scheduler started the way the app's run starts it, on a database of the
//! test's own. **What fired is read off the lines, never counted against the
//! rows**: a row exists once Postgres ran the claim, which can be before the
//! scheduler read the answer, and a shutdown landing between the two skips
//! that occurrence, as the port documents.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nest_rs_core::{App, BudgetPastNetError, injectable, module};
use nest_rs_schedule::{ScheduleModule, Scheduler, scheduled};
use nest_rs_seaorm::SeaOrmScheduleModule;
use nest_rs_testing::{
    CapturedEvent, EphemeralDatabase, HeadlessApp, LogCapture, TestAppBuilder, TransportHandle,
};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

use super::ClaimsMigrator;
use crate::harness::NoMigrations;

/// How long a live scheduler is given to reach what a test waits for. Periods
/// here are a quarter of a second, so this is a regression's bound, not a pace.
const WITHIN: Duration = Duration::from_secs(20);

/// The sentence a replica files for an occurrence whose claim shutdown cut.
const SKIPPED_AT_SHUTDOWN: &str =
    "occurrence skipped: shutdown was asked for before its lock answered the claim";

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The identity of a job this suite declares: its crate, then `host:method`.
fn job(host_method: &str) -> String {
    let krate = module_path!()
        .split_once("::")
        .map_or(module_path!(), |(krate, _)| krate);
    format!("{krate}:{host_method}")
}

/// Boot one replica from `builder` and start its scheduler. The app is leaked:
/// the transport borrows the container it owns, the way a process would hold
/// it.
async fn replica(builder: TestAppBuilder) -> TransportHandle {
    let app = builder
        .build_headless()
        .await
        .expect("a replica boots with SeaOrmScheduleModule over its claims table");
    app.init().await.expect("init phases");
    let scheduler = app
        .spawn_transport(Scheduler::new())
        .await
        .expect("the scheduler configures: SeaOrmScheduleModule binds the occurrence lock");
    Box::leak(Box::new(app));
    scheduler
}

/// A replica of `M` over `database`, the pool its replicas share.
async fn replica_over<M: nest_rs_core::Module + 'static>(
    database: &EphemeralDatabase,
) -> TransportHandle {
    replica(
        HeadlessApp::builder()
            .provide_arc(database.connection())
            .module::<M>(),
    )
    .await
}

/// The instants `job` holds claims on at or after `since_ms`.
async fn claims_since(db: &DatabaseConnection, job: &str, since_ms: u64) -> BTreeSet<u64> {
    db.query_all_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT token FROM nestrs_schedule_claims WHERE starts_with(token, $1)",
        [format!("{job}:").into()],
    ))
    .await
    .expect("read the claims")
    .iter()
    .filter_map(|row| {
        row.try_get::<String>("", "token")
            .ok()?
            .rsplit(':')
            .next()?
            .parse()
            .ok()
    })
    .filter(|ms| *ms >= since_ms)
    .collect()
}

/// Poll until `job` holds at least `count` claims since `since_ms`, within
/// [`WITHIN`]; the caller asserts on what it finds.
async fn await_claims(db: &DatabaseConnection, job: &str, since_ms: u64, count: usize) {
    let deadline = tokio::time::Instant::now() + WITHIN;
    while tokio::time::Instant::now() < deadline {
        if claims_since(db, job, since_ms).await.len() >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn filed_by(event: &CapturedEvent, hosts: &[&str]) -> bool {
    event
        .field("host")
        .is_some_and(|host| hosts.contains(&host.as_str()))
}

fn occurrence_of(event: &CapturedEvent) -> Option<u64> {
    event.field("occurrence")?.parse().ok()
}

/// Hold every claim on `claimed` to what the jobs `hosts` name did with it:
/// each one fired once, or skipped by the shutdown that cut its answer — never
/// fired twice, never fired unclaimed — and no occurrence of theirs skipped for
/// any other reason.
fn assert_each_claim_fired_once(claimed: &BTreeSet<u64>, logs: &LogCapture, hosts: &[&str]) {
    let fired: Vec<u64> = logs
        .find(
            nest_rs_core::operation_log::TARGET,
            nest_rs_schedule::unit::TICK.name(),
        )
        .iter()
        .filter(|line| filed_by(line, hosts))
        .map(|line| {
            occurrence_of(line)
                .unwrap_or_else(|| panic!("a job firing once names its occurrence: {line:?}"))
        })
        .collect();
    let skipped_at_shutdown: BTreeSet<u64> = logs
        .find(nest_rs_schedule::TARGET, SKIPPED_AT_SHUTDOWN)
        .iter()
        .filter(|event| filed_by(event, hosts))
        .filter_map(occurrence_of)
        .collect();
    let once: BTreeSet<u64> = fired.iter().copied().collect();
    assert_eq!(
        once.len(),
        fired.len(),
        "an occurrence fired twice: {fired:?}"
    );
    let unclaimed: Vec<_> = once.difference(claimed).collect();
    assert!(unclaimed.is_empty(), "fired without a claim: {unclaimed:?}");
    let lost: Vec<_> = claimed
        .iter()
        .filter(|instant| !once.contains(instant) && !skipped_at_shutdown.contains(instant))
        .collect();
    assert!(
        lost.is_empty(),
        "claimed, neither fired nor skipped at shutdown: {lost:?} — fired {fired:?}"
    );
    let other_skips: Vec<_> = logs
        .events()
        .into_iter()
        .filter(|event| {
            event.message.starts_with("occurrence skipped")
                && event.message != SKIPPED_AT_SHUTDOWN
                && filed_by(event, hosts)
        })
        .collect();
    assert!(
        other_skips.is_empty(),
        "skipped otherwise: {other_skips:#?}"
    );
}

// --- the documented wiring -----------------------------------------------------

#[injectable]
#[derive(Default)]
struct WiredTasks;

#[scheduled]
impl WiredTasks {
    #[every("250ms", replicas = "one")]
    async fn sweep(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

#[module(
    imports = [ScheduleModule, SeaOrmScheduleModule],
    providers = [WiredTasks],
)]
struct WiredModule;

/// The documented wiring boots, and what it binds is Postgres's lock: every
/// occurrence the job fired is one row, keyed by the port's token verbatim,
/// recording the trace of the run that fired it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_documented_wiring_claims_each_occurrence_it_fires_in_postgres() {
    let logs = LogCapture::install_global();
    let database = EphemeralDatabase::create::<ClaimsMigrator>()
        .await
        .expect("a database holding the claims table");
    let db = database.connection();
    let started_ms = now_ms();
    let scheduler = replica_over::<WiredModule>(&database).await;
    await_claims(&db, &job("WiredTasks:sweep"), started_ms, 3).await;
    scheduler.shutdown().await.expect("clean shutdown");

    let claims = claims_since(&db, &job("WiredTasks:sweep"), started_ms).await;
    assert!(
        claims.len() >= 3,
        "a quarter-second job claimed its occurrences within {WITHIN:?}: {claims:?}"
    );
    assert_each_claim_fired_once(&claims, &logs, &["WiredTasks"]);
    let ticks: Vec<_> = logs
        .find(
            nest_rs_core::operation_log::TARGET,
            nest_rs_schedule::unit::TICK.name(),
        )
        .into_iter()
        .filter(|line| filed_by(line, &["WiredTasks"]))
        .collect();
    for instant in &claims {
        assert_eq!(
            instant % 250,
            0,
            "an instant on the epoch's period: {instant}"
        );
        let run: String = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT run FROM nestrs_schedule_claims WHERE token = $1",
                [format!("{}:{instant}", job("WiredTasks:sweep")).into()],
            ))
            .await
            .expect("read the claim")
            .expect("the claim is a row")
            .try_get("", "run")
            .expect("its run");
        assert_eq!(run.len(), 32, "the run's trace id: {run}");
        if let Some(tick) = ticks
            .iter()
            .find(|tick| occurrence_of(tick) == Some(*instant))
        {
            assert_eq!(
                tick.trace_id.as_deref(),
                Some(run.as_str()),
                "the claim records the trace of the run that fired it"
            );
        }
    }
}

// --- two replicas ---------------------------------------------------------------

#[injectable]
#[derive(Default)]
struct ReplicatedTasks;

#[scheduled]
impl ReplicatedTasks {
    #[every("250ms", replicas = "one")]
    async fn sweep(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

#[module(
    imports = [ScheduleModule, SeaOrmScheduleModule],
    providers = [ReplicatedTasks],
)]
struct ReplicatedModule;

/// Two replicas sharing one Postgres fire each occurrence once between them:
/// every claim fired once, and the replica that lost a contested occurrence
/// says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_replicas_sharing_postgres_fire_each_occurrence_once() {
    let logs = LogCapture::install_global();
    let database = EphemeralDatabase::create::<ClaimsMigrator>()
        .await
        .expect("a database holding the claims table");
    let db = database.connection();
    let started_ms = now_ms();
    let first = replica_over::<ReplicatedModule>(&database).await;
    let second = replica_over::<ReplicatedModule>(&database).await;
    let both_up_ms = now_ms();
    await_claims(&db, &job("ReplicatedTasks:sweep"), both_up_ms, 4).await;
    first.shutdown().await.expect("clean shutdown");
    second.shutdown().await.expect("clean shutdown");

    let contested = claims_since(&db, &job("ReplicatedTasks:sweep"), both_up_ms).await;
    assert!(
        contested.len() >= 4,
        "occurrences were claimed with both replicas up, within {WITHIN:?}: {contested:?}"
    );
    let claims = claims_since(&db, &job("ReplicatedTasks:sweep"), started_ms).await;
    assert_each_claim_fired_once(&claims, &logs, &["ReplicatedTasks"]);
    let lost = logs
        .find(
            nest_rs_schedule::TARGET,
            "occurrence claimed by another replica",
        )
        .into_iter()
        .filter(|event| filed_by(event, &["ReplicatedTasks"]))
        .count();
    assert!(
        lost >= 1,
        "the replica that lost a contested occurrence says so, and none did"
    );
}

// --- what the boot refuses -------------------------------------------------------

#[module(imports = [ScheduleModule, SeaOrmScheduleModule])]
struct BareLockModule;

/// A database the claims table was never migrated into refuses the boot,
/// naming the migration that creates it — before any occurrence is due.
#[tokio::test]
async fn the_boot_refuses_naming_the_remedy_when_the_table_is_missing() {
    let refused = HeadlessApp::builder()
        .module::<BareLockModule>()
        .ephemeral_database::<NoMigrations>()
        .build_headless()
        .await
        .err()
        .expect("a lock without its table refuses the boot");
    assert!(
        format!("{refused:#}").contains(
            "the schedule's claims table `nestrs_schedule_claims` is missing: run `nestrs g \
             migration nestrs_schedule_claims`, then `nestrs run db up`"
        ),
        "{refused:#}"
    );
}

/// The pool's budget must answer before the scheduler stops waiting on the
/// lock: one at the scheduler's net fails the boot, naming both.
#[tokio::test]
async fn a_pool_budget_at_the_schedulers_net_fails_the_boot() {
    let Err(refused) = App::builder()
        .provide(crate::module::config(Some(nest_rs_schedule::LOCK_TIMEOUT)))
        .module::<BareLockModule>()
        .build()
        .await
    else {
        panic!("a pool waiting as long as the scheduler must not boot");
    };
    let refused = refused
        .downcast::<BudgetPastNetError>()
        .unwrap_or_else(|other| panic!("not a budget refusal: {other:#}"));
    assert_eq!(
        (refused.resource, refused.port, refused.net),
        (
            "the SeaORM pool",
            "the scheduler",
            nest_rs_schedule::LOCK_TIMEOUT
        )
    );
}
