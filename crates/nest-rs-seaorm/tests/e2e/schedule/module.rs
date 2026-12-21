//! A scheduled job declared `replicas = "one"` fires once per occurrence across
//! the replicas of an app, against Postgres — through the occurrence lock
//! `SeaOrmScheduleModule` binds — a run outlasting its period, a renamed job
//! pinning its `key`, what an outage or a lost answer costs it, the grants its
//! page prescribes and its schema's, and what the binding refuses at boot.
//!
//! Every app here is the documented wiring — `ScheduleModule`,
//! `SeaOrmScheduleModule` and a `#[scheduled]` host — booted headless, with
//! its scheduler started the way the app's run starts it, on a database of the
//! test's own. **What fired is read off the lines, never counted against the
//! rows**: a row exists once Postgres ran the claim, which can be before the
//! scheduler read the answer, and a shutdown landing between the two skips
//! that occurrence, as the port documents.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nest_rs_core::{App, BudgetPastNetError, injectable, module};
use nest_rs_schedule::{ScheduleModule, Scheduler, scheduled};
use nest_rs_seaorm::{SeaOrmConfig, SeaOrmScheduleModule};
use nest_rs_testing::{
    CapturedEvent, EphemeralDatabase, HeadlessApp, LogCapture, TestAppBuilder, TransportHandle,
};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

use super::{PostgresDouble, Relay, WITHIN, claims_database, pool_pinged_never};
use crate::harness::NoMigrations;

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

/// Every token in the table that is not a claim of `job`'s, `{job}:` and the
/// occurrence's instant in milliseconds: the database is the test's own, so
/// the lock writes claims of that job and nothing else.
async fn stray_tokens(db: &DatabaseConnection, job: &str) -> Vec<String> {
    let claim = format!("{job}:");
    db.query_all_raw(Statement::from_string(
        DbBackend::Postgres,
        "SELECT token FROM nestrs_schedule_claims",
    ))
    .await
    .expect("read the claims")
    .iter()
    .map(|row| row.try_get::<String>("", "token").expect("a token"))
    .filter(|token| {
        token.strip_prefix(&claim).is_none_or(|instant| {
            instant.is_empty() || !instant.bytes().all(|b| b.is_ascii_digit())
        })
    })
    .collect()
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
    let database = claims_database().await;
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
        let claim = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT run, claimed_by, \
                 (EXTRACT(EPOCH FROM expires_at - now()) * 1000)::bigint AS left_ms \
                 FROM nestrs_schedule_claims WHERE token = $1",
                [format!("{}:{instant}", job("WiredTasks:sweep")).into()],
            ))
            .await
            .expect("read the claim")
            .expect("the claim is a row");
        let run: String = claim.try_get("", "run").expect("its run");
        let holder: String = claim.try_get("", "claimed_by").expect("its holder");
        let left: i64 = claim.try_get("", "left_ms").expect("its hold's remainder");
        assert_eq!(run.len(), 32, "the run's trace id: {run}");
        assert!(!holder.is_empty(), "the claim records its process");
        assert!(
            (1..=60_000).contains(&left),
            "the claim ends within the port's one-minute hold, it has {left} ms left"
        );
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
    let booted = logs.expect_one(nest_rs_schedule::TARGET, "mounted");
    assert_eq!(
        booted.field("key"),
        Some(job("WiredTasks:sweep").replace(':', "::")),
        "the boot names the identity a key would pin"
    );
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
/// every claim fired once, the replica that lost a contested occurrence says
/// so, and the table holds claims and nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_replicas_sharing_postgres_fire_each_occurrence_once() {
    let logs = LogCapture::install_global();
    let database = claims_database().await;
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
    let stray = stray_tokens(&db, &job("ReplicatedTasks:sweep")).await;
    assert!(
        stray.is_empty(),
        "the occurrence lock writes claims and nothing else: {stray:?}"
    );
}

// --- a long run holds nothing ----------------------------------------------------

static OVERLAP_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
static OVERLAP_MOST: AtomicUsize = AtomicUsize::new(0);

#[injectable]
#[derive(Default)]
struct OverlapTasks;

#[scheduled]
impl OverlapTasks {
    #[every("250ms", replicas = "one")]
    async fn purge(&self) -> anyhow::Result<()> {
        let in_flight = OVERLAP_IN_FLIGHT.fetch_add(1, Ordering::SeqCst) + 1;
        OVERLAP_MOST.fetch_max(in_flight, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        OVERLAP_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

#[module(
    imports = [ScheduleModule, SeaOrmScheduleModule],
    providers = [OverlapTasks],
)]
struct OverlapModule;

/// Three replicas of a job whose run lasts nearly five periods. Once per
/// occurrence is all `replicas = "one"` holds to: a run holds nothing past its
/// claim, so the idle replicas claim and fire the next occurrences while it
/// goes on — each once — and the runs overlap across replicas.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_outlasting_its_period_leaves_the_next_occurrences_to_its_peers() {
    let logs = LogCapture::install_global();
    let database = claims_database().await;
    let db = database.connection();
    let started_ms = now_ms();
    let replicas = [
        replica_over::<OverlapModule>(&database).await,
        replica_over::<OverlapModule>(&database).await,
        replica_over::<OverlapModule>(&database).await,
    ];
    nest_rs_testing::wait_until(WITHIN, || OVERLAP_MOST.load(Ordering::SeqCst) >= 2).await;
    for replica in replicas {
        replica.shutdown().await.expect("clean shutdown");
    }

    assert!(
        OVERLAP_MOST.load(Ordering::SeqCst) >= 2,
        "a peer fired the next occurrence while a run went on"
    );
    let claims = claims_since(&db, &job("OverlapTasks:purge"), started_ms).await;
    assert!(claims.len() >= 2, "{claims:?}");
    assert_each_claim_fired_once(&claims, &logs, &["OverlapTasks"]);
    let stray = stray_tokens(&db, &job("OverlapTasks:purge")).await;
    assert!(
        stray.is_empty(),
        "the occurrence lock writes claims and nothing else: {stray:?}"
    );
}

// --- a rename pinned by `key` -----------------------------------------------------

/// The job as the release before a rename declares it: `InvoiceTasks::close_day`,
/// whose identity is derived — this crate, the type, the method.
mod before {
    use nest_rs_core::{injectable, module};
    use nest_rs_schedule::{ScheduleModule, scheduled};
    use nest_rs_seaorm::SeaOrmScheduleModule;

    #[injectable]
    #[derive(Default)]
    pub(super) struct InvoiceTasks;

    #[scheduled]
    impl InvoiceTasks {
        #[every("250ms", replicas = "one")]
        async fn close_day(&self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[module(
        imports = [ScheduleModule, SeaOrmScheduleModule],
        providers = [InvoiceTasks],
    )]
    pub(super) struct BeforeModule;
}

/// The same job after the rename — another type, another method, another
/// module — pinning the identity it had.
mod after {
    use nest_rs_core::{injectable, module};
    use nest_rs_schedule::{ScheduleModule, scheduled};
    use nest_rs_seaorm::SeaOrmScheduleModule;

    #[injectable]
    #[derive(Default)]
    pub(super) struct LedgerTasks;

    #[scheduled]
    impl LedgerTasks {
        #[every("250ms", replicas = "one", key = "e2e::InvoiceTasks::close_day")]
        async fn close(&self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[module(
        imports = [ScheduleModule, SeaOrmScheduleModule],
        providers = [LedgerTasks],
    )]
    pub(super) struct AfterModule;
}

/// A rename starts a new job, and during the rolling deploy that ships it the
/// old replicas and the new would each fire every occurrence. `key` pins the
/// identity the job had, copied from the old build's boot line: a replica of
/// each build claims the same rows, and the two fire each occurrence once
/// between them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_renamed_job_pinning_its_key_shares_its_occurrences_with_the_old_build() {
    let logs = LogCapture::install_global();
    let database = claims_database().await;
    let db = database.connection();
    let pinned = job("InvoiceTasks:close_day");
    let started_ms = now_ms();
    let old = replica_over::<before::BeforeModule>(&database).await;
    let new = replica_over::<after::AfterModule>(&database).await;
    let both_up_ms = now_ms();
    let booted_key = |provider: &str| {
        logs.find(nest_rs_schedule::TARGET, "mounted")
            .into_iter()
            .find(|line| line.field("host").as_deref() == Some(provider))
            .and_then(|line| line.field("key"))
    };
    assert_eq!(
        booted_key("LedgerTasks"),
        booted_key("InvoiceTasks"),
        "the renamed job pins the identity the old build's boot line names"
    );
    await_claims(&db, &pinned, both_up_ms, 6).await;
    old.shutdown().await.expect("clean shutdown");
    new.shutdown().await.expect("clean shutdown");

    let claims = claims_since(&db, &pinned, started_ms).await;
    assert!(
        claims_since(&db, &pinned, both_up_ms).await.len() >= 6,
        "both builds up, within {WITHIN:?}: {claims:?}"
    );
    assert_each_claim_fired_once(&claims, &logs, &["InvoiceTasks", "LedgerTasks"]);
    assert!(
        claims_since(&db, &job("LedgerTasks:close"), started_ms)
            .await
            .is_empty(),
        "the renamed job claims under its key, never under its new name"
    );
}

// --- what the boot refuses -------------------------------------------------------

#[module(imports = [ScheduleModule, SeaOrmScheduleModule])]
struct BareLockModule;

/// The boot's proof is one statement on the wire, recorded once as a client
/// operation, as a claim is.
#[tokio::test]
async fn the_boots_proof_is_recorded_once_as_a_client_operation() {
    let database = claims_database().await;
    crate::statements::record_operations();
    let app = HeadlessApp::builder()
        .provide_arc(database.connection())
        .module::<BareLockModule>()
        .build_headless()
        .await
        .expect("the lock proves its table and boots");
    assert_eq!(crate::statements::recorded(), ["SELECT"]);
    assert_eq!(crate::statements::recorded_outcomes(), [(None, None)]);
    app.close().await;
}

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

// --- an outage and a lost answer ------------------------------------------------

/// A replica of `M` whose pool reaches `database` through `double`, waiting a
/// second at most for a connection and Postgres a second for a statement — so a
/// claim Postgres cannot answer is skipped within two.
async fn replica_through<M: nest_rs_core::Module + 'static>(
    double: &PostgresDouble,
    database: &EphemeralDatabase,
) -> TransportHandle {
    replica(
        HeadlessApp::builder()
            .provide(SeaOrmConfig {
                url: double.url(database).into(),
                connect_timeout: Duration::from_secs(1),
                statement_timeout: Duration::from_secs(1),
                ..SeaOrmConfig::default()
            })
            .module::<M>(),
    )
    .await
}

/// The skips `host` filed for a claim its lock could not answer.
fn unanswered(logs: &LogCapture, host: &str) -> Vec<CapturedEvent> {
    logs.find(
        nest_rs_schedule::TARGET,
        "occurrence skipped: its lock could not be claimed",
    )
    .into_iter()
    .filter(|event| filed_by(event, &[host]))
    .collect()
}

/// What a skip says of a claim never sent, on the one-second connection budget
/// of [`pool_pinged_never`].
const NEVER_SENT: &str = "the statement was not sent within 1000ms, the pool's connection \
                          budget: the pool lent no connection, so nothing ran";

/// What a skip says of a claim whose answer was given up, past that pool's two
/// budgets.
const ANSWER_LOST: &str = "Postgres did not answer within 2000ms, the pool's connection and \
                           statement budgets: the statement may have run";

/// The skips `host` filed whose `error` holds `sentence`.
fn skipped_saying(logs: &LogCapture, host: &str, sentence: &str) -> Vec<CapturedEvent> {
    unanswered(logs, host)
        .into_iter()
        .filter(|skip| {
            skip.field("error")
                .is_some_and(|error| error.contains(sentence))
        })
        .collect()
}

/// Whether Postgres holds a claim on `host_method`'s occurrence at `instant`.
async fn ran(db: &DatabaseConnection, host_method: &str, instant: u64) -> bool {
    db.query_one_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT EXISTS (SELECT 1 FROM nestrs_schedule_claims WHERE token = $1) AS ran",
        [format!("{}:{instant}", job(host_method)).into()],
    ))
    .await
    .expect("read the claim")
    .expect("one row")
    .try_get("", "ran")
    .expect("a boolean")
}

/// The occurrences `host`'s job fired, read off its tick lines.
fn fired(logs: &LogCapture, host: &str) -> BTreeSet<u64> {
    logs.find(
        nest_rs_core::operation_log::TARGET,
        nest_rs_schedule::unit::TICK.name(),
    )
    .iter()
    .filter(|line| filed_by(line, &[host]))
    .filter_map(occurrence_of)
    .collect()
}

static OUTAGE_RUNS: AtomicUsize = AtomicUsize::new(0);

#[injectable]
#[derive(Default)]
struct OutageTasks;

#[scheduled]
impl OutageTasks {
    #[every("250ms", replicas = "one")]
    async fn sweep(&self) -> anyhow::Result<()> {
        OUTAGE_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[module(
    imports = [ScheduleModule, SeaOrmScheduleModule],
    providers = [OutageTasks],
)]
struct OutageModule;

/// Postgres going away while the schedule runs: no occurrence fires while its
/// claim cannot be made — firing unclaimed would fire it on every replica —
/// each one skipped is said at `warn` with the job, the occurrence and why,
/// and once Postgres answers again the schedule claims and fires without a
/// restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_postgres_outage_skips_occurrences_aloud_and_the_schedule_recovers() {
    let logs = LogCapture::install_global();
    let database = claims_database().await;
    let double = PostgresDouble::start(&database).await;
    let scheduler = replica_through::<OutageModule>(&double, &database).await;
    nest_rs_testing::wait_until(WITHIN, || OUTAGE_RUNS.load(Ordering::SeqCst) >= 1).await;
    assert!(
        OUTAGE_RUNS.load(Ordering::SeqCst) >= 1,
        "the job fires through the double before the outage"
    );

    double.set(Relay::Severed);
    nest_rs_testing::wait_until(WITHIN, || !unanswered(&logs, "OutageTasks").is_empty()).await;
    let first_skips = unanswered(&logs, "OutageTasks").len();
    assert!(first_skips >= 1, "an occurrence lost to the outage is said");
    let runs_in_outage = OUTAGE_RUNS.load(Ordering::SeqCst);
    nest_rs_testing::wait_until(WITHIN, || {
        unanswered(&logs, "OutageTasks").len() >= first_skips + 2
    })
    .await;
    assert!(
        unanswered(&logs, "OutageTasks").len() >= first_skips + 2,
        "every occurrence of the outage is skipped aloud, not only the first"
    );
    assert_eq!(
        OUTAGE_RUNS.load(Ordering::SeqCst),
        runs_in_outage,
        "no occurrence fires while its claim cannot be made"
    );

    double.set(Relay::Through);
    nest_rs_testing::wait_until(WITHIN, || {
        OUTAGE_RUNS.load(Ordering::SeqCst) > runs_in_outage
    })
    .await;
    assert!(
        OUTAGE_RUNS.load(Ordering::SeqCst) > runs_in_outage,
        "the schedule fires again once Postgres answers, within {WITHIN:?}"
    );
    scheduler.shutdown().await.expect("clean shutdown");

    let skip = unanswered(&logs, "OutageTasks").remove(0);
    assert_eq!(skip.level, "warn");
    assert_eq!(skip.field("method").as_deref(), Some("sweep"));
    assert!(
        occurrence_of(&skip).is_some_and(|ms| ms % 250 == 0),
        "names the occurrence it skipped: {skip:?}"
    );
    assert!(
        skip.field("error").is_some_and(|error| !error.is_empty()),
        "names why Postgres could not answer: {skip:?}"
    );
}

static STALLED_RUNS: AtomicUsize = AtomicUsize::new(0);

#[injectable]
#[derive(Default)]
struct StalledTasks;

#[scheduled]
impl StalledTasks {
    #[every("250ms", replicas = "one")]
    async fn sweep(&self) -> anyhow::Result<()> {
        STALLED_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[module(
    imports = [ScheduleModule, SeaOrmScheduleModule],
    providers = [StalledTasks],
)]
struct StalledModule;

/// A claim Postgres ran but whose answer never reached the scheduler — held
/// past the pool's budgets — skips its occurrence, which nobody fires, and
/// costs nothing more: the lock gives the answer up within those budgets, not
/// the scheduler's fifty-second net, so once Postgres answers again the next
/// occurrence is claimed and fired on time. A claim the pool lent no connection
/// first (its one connection out, as sqlx's release ping holds it under load)
/// is skipped saying it was never sent, and Postgres holds no row for it: each
/// skip is read by its sentence, the lost answer's among those filed once the
/// double watches for the claim.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_whose_answer_is_lost_costs_that_occurrence_alone() {
    let logs = LogCapture::install_global();
    let database = claims_database().await;
    let db = database.connection();
    let double = PostgresDouble::start(&database).await;
    let pool = pool_pinged_never(&double, &database).await;
    let scheduler = replica(
        HeadlessApp::builder()
            .provide(pool.clone())
            .module::<StalledModule>(),
    )
    .await;
    nest_rs_testing::wait_until(WITHIN, || STALLED_RUNS.load(Ordering::SeqCst) >= 2).await;
    assert!(
        STALLED_RUNS.load(Ordering::SeqCst) >= 2,
        "the job fires through the double"
    );

    let mut out = None;
    nest_rs_testing::wait_until(WITHIN, || {
        out = pool.get_postgres_connection_pool().try_acquire();
        out.is_some()
    })
    .await;
    nest_rs_testing::wait_until(WITHIN, || {
        !skipped_saying(&logs, "StalledTasks", NEVER_SENT).is_empty()
    })
    .await;

    let holder: String = db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT claimed_by FROM nestrs_schedule_claims LIMIT 1",
        ))
        .await
        .expect("read who claims")
        .expect("a claim the lock wrote")
        .try_get("", "claimed_by")
        .expect("who claims");
    // The pool's one connection is out, so no claim is in flight: a skip filed by now is an
    // earlier claim's, lost to a stalled runner, which Postgres may never have run.
    let lost_before = skipped_saying(&logs, "StalledTasks", ANSWER_LOST).len();
    // Only a claim binds who claims: the answer held back is a claim's own.
    double.hold_from(&holder);
    drop(out);
    nest_rs_testing::wait_until(WITHIN, || {
        skipped_saying(&logs, "StalledTasks", ANSWER_LOST).len() > lost_before
    })
    .await;
    double.set(Relay::Through);
    let runs_at_resume = STALLED_RUNS.load(Ordering::SeqCst);
    nest_rs_testing::wait_until(WITHIN, || {
        STALLED_RUNS.load(Ordering::SeqCst) > runs_at_resume
    })
    .await;
    assert!(
        STALLED_RUNS.load(Ordering::SeqCst) > runs_at_resume,
        "the schedule fires again once Postgres answers, within {WITHIN:?}"
    );
    scheduler.shutdown().await.expect("clean shutdown");

    let unsent = occurrence_of(&skipped_saying(&logs, "StalledTasks", NEVER_SENT).remove(0))
        .expect("a claim never sent is skipped aloud");
    assert!(
        !ran(&db, "StalledTasks:sweep", unsent).await,
        "Postgres ran nothing for a claim never sent"
    );
    let lost =
        occurrence_of(&skipped_saying(&logs, "StalledTasks", ANSWER_LOST).remove(lost_before))
            .expect("a claim whose answer was held past the budgets is skipped aloud");
    nest_rs_testing::wait_for(WITHIN, || ran(&db, "StalledTasks:sweep", lost)).await;
    assert!(
        ran(&db, "StalledTasks:sweep", lost).await,
        "Postgres ran the claim whose answer was lost"
    );
    let fired = fired(&logs, "StalledTasks");
    assert!(
        !fired.contains(&lost) && !fired.contains(&unsent),
        "and nobody fired either occurrence: at most once"
    );
}

// --- the grants its page prescribes ---------------------------------------------

/// The line of `seaorm-schedule/index.mdx`'s one `` ```sql title="{title}" `` block.
fn documented_block(title: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/src/content/docs/seaorm-schedule/index.mdx");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("the page {} reads: {error}", path.display()));
    let fence = format!("```sql title=\"{title}\"");
    let mut blocks = text
        .lines()
        .zip(text.lines().skip(1))
        .filter(|(line, _)| line.trim() == fence)
        .map(|(_, grant)| grant.trim().to_owned());
    let grant = blocks
        .next()
        .unwrap_or_else(|| panic!("seaorm-schedule/index.mdx holds a block titled `{title}`"));
    assert!(
        blocks.next().is_none(),
        "seaorm-schedule/index.mdx holds one block titled `{title}`"
    );
    grant
}

/// The grant `seaorm-schedule/index.mdx` prescribes on the lock's table.
fn documented_grants() -> String {
    documented_block("Postgres grants — schedule")
}

/// The grant `seaorm-schedule/index.mdx` prescribes on a schema closed to the role.
fn documented_schema_grant() -> String {
    documented_block("Postgres schema grant — schedule")
}

/// The password every role a test creates is given — a fixture, never a
/// secret.
const ROLE_PASSWORD: &str = "nestrs-e2e-role";

/// A login role of the test's own on its database, holding only what a test
/// grants it; dropped with what it was granted when the test ends.
struct ConfinedRole {
    name: String,
    database_url: String,
    /// The search path its connections open with, as a startup option sets
    /// it: verbatim, where `SET` would quote or lowercase it.
    search_path: Option<&'static str>,
}

impl ConfinedRole {
    async fn create(database: &EphemeralDatabase) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        let name = format!("nestrs_e2e_schedule_{}_{nanos}", std::process::id());
        database
            .connection()
            .execute_unprepared(&format!(
                "CREATE ROLE \"{name}\" LOGIN PASSWORD '{ROLE_PASSWORD}'"
            ))
            .await
            .expect("create the role");
        Self {
            name,
            database_url: database.url().to_owned(),
            search_path: None,
        }
    }

    /// This role, its connections opening with `path` as their search path.
    fn searching(mut self, path: &'static str) -> Self {
        self.search_path = Some(path);
        self
    }

    /// Run `statement` on `db`, its `<role>` naming this role.
    async fn granted(&self, db: &DatabaseConnection, statement: &str) {
        db.execute_unprepared(&statement.replace("<role>", &format!("\"{}\"", self.name)))
            .await
            .expect("grant the role");
    }

    /// The test's database, as this role.
    fn url(&self) -> String {
        let url = nest_rs_testing::url_as(&self.database_url, &self.name, ROLE_PASSWORD);
        let Some(path) = self.search_path else {
            return url;
        };
        let separator = if url.contains('?') { '&' } else { '?' };
        format!("{url}{separator}options=-c%20search_path%3D{path}")
    }

    /// The pool's configuration, connecting as this role.
    fn config(&self) -> SeaOrmConfig {
        SeaOrmConfig {
            url: self.url().into(),
            ..SeaOrmConfig::default()
        }
    }
}

impl Drop for ConfinedRole {
    fn drop(&mut self) {
        // A runtime on its own thread, as `EphemeralDatabase`'s drop, so
        // teardown works whatever the test runtime's flavour.
        let (name, url) = (
            std::mem::take(&mut self.name),
            std::mem::take(&mut self.database_url),
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "teardown is best-effort: a role left behind holds nothing once its database is dropped"
        )]
        let _ = std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(async move {
                if let Ok(admin) = sea_orm::Database::connect(crate::harness::options(url)).await {
                    let _ = admin
                        .execute_unprepared(&format!("DROP OWNED BY \"{name}\""))
                        .await;
                    let _ = admin
                        .execute_unprepared(&format!("DROP ROLE IF EXISTS \"{name}\""))
                        .await;
                }
            });
        })
        .join();
    }
}

#[injectable]
#[derive(Default)]
struct ConfinedTasks;

#[scheduled]
impl ConfinedTasks {
    #[every("250ms", replicas = "one")]
    async fn sweep(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

#[module(
    imports = [ScheduleModule, SeaOrmScheduleModule],
    providers = [ConfinedTasks],
)]
struct ConfinedModule;

/// A role holding exactly the grants the page prescribes boots a scheduler
/// that claims each occurrence it fires.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scheduler_claims_through_exactly_the_grants_its_page_prescribes() {
    let logs = LogCapture::install_global();
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    let started_ms = now_ms();
    let scheduler = replica(
        HeadlessApp::builder()
            .provide(role.config())
            .module::<ConfinedModule>(),
    )
    .await;
    await_claims(&db, &job("ConfinedTasks:sweep"), started_ms, 3).await;
    scheduler.shutdown().await.expect("clean shutdown");

    let claims = claims_since(&db, &job("ConfinedTasks:sweep"), started_ms).await;
    assert!(
        claims.len() >= 3,
        "a scheduler on the page's grants claimed its occurrences within {WITHIN:?}: {claims:?}"
    );
    assert_each_claim_fired_once(&claims, &logs, &["ConfinedTasks"]);
}

/// A role its grants leave short of a claim refuses the boot, naming what is
/// withheld and the page's grant — never the role or its password.
#[tokio::test]
async fn the_boot_refuses_a_role_its_grants_do_not_cover_naming_what_is_withheld() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    role.granted(
        &database.connection(),
        "GRANT SELECT, INSERT ON nestrs_schedule_claims TO <role>",
    )
    .await;
    let refused = HeadlessApp::builder()
        .provide(role.config())
        .module::<BareLockModule>()
        .build_headless()
        .await
        .err()
        .expect("a role that may not claim refuses the boot");
    let refused = format!("{refused:#}");
    assert!(
        refused.contains("withholds `UPDATE`, `DELETE`"),
        "{refused}"
    );
    assert!(
        refused.contains(documented_grants().trim_end_matches(';')),
        "{refused}"
    );
    assert!(
        refused.contains(&nest_rs_config::var_name("seaorm", "URL")),
        "{refused}"
    );
    assert!(!refused.contains(&role.name), "{refused}");
    assert!(!refused.contains(ROLE_PASSWORD), "{refused}");
}

/// A role whose sessions open read-only — as on a hot standby or a reader
/// endpoint — refuses the boot whatever its grants, since every claim writes:
/// naming the variable to point at a primary, never the role or its password.
#[tokio::test]
async fn the_boot_refuses_a_role_whose_sessions_open_read_only() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    role.granted(
        &db,
        "ALTER ROLE <role> SET default_transaction_read_only = on",
    )
    .await;
    let refused = HeadlessApp::builder()
        .provide(role.config())
        .module::<BareLockModule>()
        .build_headless()
        .await
        .err()
        .expect("a role that may only read refuses the boot");
    let refused = format!("{refused:#}");
    let url = nest_rs_config::var_name("seaorm", "URL");
    assert!(
        refused.contains(&format!(
            "the schedule's claims table `nestrs_schedule_claims` is read-only to the role \
             {url} names"
        )),
        "{refused}"
    );
    assert!(refused.contains("transaction_read_only"), "{refused}");
    assert!(!refused.contains(&role.name), "{refused}");
    assert!(!refused.contains(ROLE_PASSWORD), "{refused}");
}

/// The proof is awaited as a claim is: a Postgres that never answers it fails
/// the boot within the pool's two budgets, naming the table it asked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_gives_up_a_proof_postgres_never_answers() {
    let database = claims_database().await;
    let double = PostgresDouble::start(&database).await;
    let pool = pool_pinged_never(&double, &database).await;
    pool.execute_unprepared("SELECT 1")
        .await
        .expect("Postgres answers through the double");
    // A connection handed back is asked whether it answers before it is idle.
    nest_rs_testing::wait_until(WITHIN, || {
        pool.get_postgres_connection_pool().num_idle() == 1
    })
    .await;
    double.set(Relay::Holding);
    let booted = tokio::time::timeout(
        WITHIN,
        HeadlessApp::builder()
            .provide(pool)
            .module::<BareLockModule>()
            .build_headless(),
    )
    .await;
    double.set(Relay::Through);
    let refused = booted
        .expect("the boot gives up the proof within the pool's budgets")
        .err()
        .expect("a proof never answered refuses the boot");
    let refused = format!("{refused:#}");
    assert!(
        refused.contains("Postgres did not answer within 2000ms"),
        "{refused}"
    );
    assert!(
        refused.contains("when asked for the schedule's claims table `nestrs_schedule_claims`"),
        "{refused}"
    );
}

/// The boot of a bare lock as `role`, refused: its error, every cause printed.
async fn refused_as(role: &ConfinedRole) -> String {
    let refused = HeadlessApp::builder()
        .provide(role.config())
        .module::<BareLockModule>()
        .build_headless()
        .await
        .err()
        .expect("a role the claims table's schema is closed to refuses the boot");
    format!("{refused:#}")
}

/// `role`'s boot is refused naming `schema`, as SQL writes it, and the page's
/// schema grant — never the migration, the role but as that schema, or its
/// password — and once that grant is run, a scheduler boots as `role`.
async fn assert_closed_then_granted(
    database: &EphemeralDatabase,
    role: &ConfinedRole,
    schema: &str,
) {
    let refused = refused_as(role).await;
    let url = nest_rs_config::var_name("seaorm", "URL");
    assert!(
        refused.contains(&format!(
            "is in the schema `{schema}`, which withholds `USAGE` from the role {url} names"
        )),
        "{refused}"
    );
    let grant = documented_schema_grant().replace("<schema>", schema);
    assert!(refused.contains(grant.trim_end_matches(';')), "{refused}");
    assert!(!refused.contains("is missing"), "{refused}");
    assert!(
        !refused.replace(schema, "").contains(&role.name),
        "{refused}"
    );
    assert!(!refused.contains(ROLE_PASSWORD), "{refused}");

    role.granted(&database.connection(), &grant).await;
    replica(
        HeadlessApp::builder()
            .provide(role.config())
            .module::<ConfinedModule>(),
    )
    .await
    .shutdown()
    .await
    .expect("clean shutdown");
}

/// A role granted the table in a `public` schema revoked from `PUBLIC` is told
/// the schema withholds `USAGE` and the grant opening it, not that the table
/// is missing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_tells_a_public_schema_closed_to_the_role_from_a_missing_table() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    db.execute_unprepared("REVOKE ALL ON SCHEMA public FROM PUBLIC")
        .await
        .expect("close the public schema");
    assert_closed_then_granted(&database, &role, "public").await;
}

/// A role whose search path names a schema of the app's own, closed to it, is
/// told that schema as SQL writes it, quotes included, a comma inside them too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_tells_a_schema_of_the_apps_own_closed_to_the_role_from_a_missing_table() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    db.execute_unprepared("CREATE SCHEMA \"Claims, Kept\"")
        .await
        .expect("create the schema");
    db.execute_unprepared("ALTER TABLE nestrs_schedule_claims SET SCHEMA \"Claims, Kept\"")
        .await
        .expect("move the claims table");
    role.granted(&db, "ALTER ROLE <role> SET search_path = \"Claims, Kept\"")
        .await;
    assert_closed_then_granted(&database, &role, "\"Claims, Kept\"").await;
}

/// The default search path's `$user` is read as the connected role, in whatever
/// case an unquoted entry writes it: a table moved into a schema named for the
/// role, closed to it, is told apart from a missing one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_reads_the_search_paths_user_as_the_connected_role() {
    let database = claims_database().await;
    let mut role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    role.granted(&db, "CREATE SCHEMA <role>").await;
    role.granted(&db, "ALTER TABLE nestrs_schedule_claims SET SCHEMA <role>")
        .await;
    role.search_path = Some("$USER");
    let refused = refused_as(&role).await;
    assert!(
        refused.contains(&format!("is in the schema `{}`", role.name)),
        "{refused}"
    );
    role.search_path = None;
    assert_closed_then_granted(&database, &role, &role.name).await;
}

/// A search path entry written unquoted is folded by Postgres, ASCII letters
/// alone in a UTF-8 database: a role whose connections open searching `ÉQUIPE`
/// is told the schema `"Équipe"` withholds `USAGE`, never that the table is
/// missing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_folds_an_unquoted_search_path_entry_as_postgres_does() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database)
        .await
        .searching("%C3%89QUIPE");
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    db.execute_unprepared("CREATE SCHEMA \"Équipe\"")
        .await
        .expect("create the schema");
    db.execute_unprepared("ALTER TABLE nestrs_schedule_claims SET SCHEMA \"Équipe\"")
        .await
        .expect("move the claims table");
    assert_closed_then_granted(&database, &role, "\"Équipe\"").await;
}

/// A search path entry of digits names the schema spelled so, where
/// `to_regnamespace` would read an OID.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_reads_a_search_path_entry_of_digits_as_the_schema_it_names() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    db.execute_unprepared("CREATE SCHEMA \"123\"")
        .await
        .expect("create the schema");
    db.execute_unprepared("ALTER TABLE nestrs_schedule_claims SET SCHEMA \"123\"")
        .await
        .expect("move the claims table");
    role.granted(&db, "ALTER ROLE <role> SET search_path = 123")
        .await;
    assert_closed_then_granted(&database, &role, "\"123\"").await;
}

/// Of two schemas on the role's search path, both closed to it and both holding
/// a table of the lock's name, the boot names the one the path reaches first,
/// where a claim lands once it is opened, whatever their names' order.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_names_the_closed_schema_the_search_path_reaches_first() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    db.execute_unprepared("CREATE SCHEMA tenant")
        .await
        .expect("create the schema the path reaches first");
    db.execute_unprepared("ALTER TABLE nestrs_schedule_claims SET SCHEMA tenant")
        .await
        .expect("move the claims table");
    db.execute_unprepared("CREATE SCHEMA archive")
        .await
        .expect("create the schema the path reaches last");
    db.execute_unprepared("CREATE TABLE archive.nestrs_schedule_claims (token text PRIMARY KEY)")
        .await
        .expect("a table of the lock's name the path reaches last");
    role.granted(&db, "ALTER ROLE <role> SET search_path = tenant, archive")
        .await;
    assert_closed_then_granted(&database, &role, "tenant").await;
}

/// A role whose search path reaches a claims table in a schema closed to it,
/// then another it may use, is refused naming both: its peers the first is open
/// to claim there. Either remedy the refusal prints then boots it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_boot_refuses_a_role_claiming_past_a_closed_schema_that_holds_the_table() {
    let database = claims_database().await;
    let role = ConfinedRole::create(&database).await;
    let db = database.connection();
    role.granted(&db, &documented_grants()).await;
    db.execute_unprepared("CREATE SCHEMA tenant")
        .await
        .expect("create the schema the path reaches first");
    db.execute_unprepared("ALTER TABLE nestrs_schedule_claims SET SCHEMA tenant")
        .await
        .expect("move the claims table");
    db.execute_unprepared(
        "CREATE TABLE public.nestrs_schedule_claims \
         (LIKE tenant.nestrs_schedule_claims INCLUDING ALL)",
    )
    .await
    .expect("a table of the lock's name the role may use");
    role.granted(&db, &documented_grants()).await;
    role.granted(&db, "ALTER ROLE <role> SET search_path = tenant, public")
        .await;

    let refused = refused_as(&role).await;
    let url = nest_rs_config::var_name("seaorm", "URL");
    let grant = documented_schema_grant().replace("<schema>", "tenant");
    assert!(
        refused.contains(&format!(
            "is in the schema `tenant`, which withholds `USAGE` from the role {url} names, and \
             that role would claim in another of that name, in the schema `public`"
        )),
        "{refused}"
    );
    assert!(refused.contains(grant.trim_end_matches(';')), "{refused}");
    assert!(
        refused.contains("or take `tenant` off its `search_path` to claim in `public`"),
        "{refused}"
    );
    assert!(!refused.contains(&role.name), "{refused}");
    assert!(!refused.contains(ROLE_PASSWORD), "{refused}");

    role.granted(&db, "ALTER ROLE <role> SET search_path = public")
        .await;
    HeadlessApp::builder()
        .provide(role.config())
        .module::<BareLockModule>()
        .build_headless()
        .await
        .expect("a role whose search path no longer names the closed schema boots")
        .close()
        .await;

    role.granted(&db, "ALTER ROLE <role> SET search_path = tenant, public")
        .await;
    role.granted(&db, &grant).await;
    HeadlessApp::builder()
        .provide(role.config())
        .module::<BareLockModule>()
        .build_headless()
        .await
        .expect("a role the schema is opened to boots")
        .close()
        .await;
}

/// A table of the lock's name in a schema off the role's search path is no
/// schema to grant: the boot names the migration, never that schema.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_table_of_that_name_off_the_search_path_is_no_schema_to_grant() {
    let database = EphemeralDatabase::create::<NoMigrations>()
        .await
        .expect("a database of the test's own");
    let db = database.connection();
    db.execute_unprepared("CREATE SCHEMA elsewhere")
        .await
        .expect("create the schema");
    db.execute_unprepared("CREATE TABLE elsewhere.nestrs_schedule_claims (token text PRIMARY KEY)")
        .await
        .expect("create the table off the search path");
    let role = ConfinedRole::create(&database).await;
    let refused = refused_as(&role).await;
    assert!(
        refused.contains("is missing: run `nestrs g migration nestrs_schedule_claims`"),
        "{refused}"
    );
    assert!(!refused.contains("elsewhere"), "{refused}");
}
