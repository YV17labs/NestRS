//! `SeaOrmOccurrenceLock` against Postgres, each test on a database of its own
//! holding the lock's table: what the port's contract asks of a lock, proved
//! where only Postgres can — one claim wins among many, a claim lapses with its
//! hold, a lapsed claim is pruned, a claim commits on the pool whatever the
//! unit around its caller does, and an answer that never comes, or a claim its
//! caller stops waiting on, costs that claim its connection, never the pool's
//! next claim.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nest_rs_database::{ExecutorScope, TransactionPolicy, UnitOfWork, UnitSpec, run_unit};
use nest_rs_schedule::{Occurrence, OccurrenceClaim, OccurrenceLock, OccurrenceLockError};
use nest_rs_seaorm::{SeaOrmDatabaseModule, SeaOrmOccurrenceLock};
use nest_rs_testing::{EphemeralDatabase, TestApp};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, Statement,
    TransactionTrait,
};

use super::{
    ClaimsMigrator, PostgresDouble, Relay, WITHIN, claims_database, pool_pinged_never,
    pool_pinged_never_at, pool_pinged_never_bounded,
};

fn lock_on(db: &EphemeralDatabase) -> SeaOrmOccurrenceLock {
    SeaOrmOccurrenceLock::new((*db.connection()).clone())
}

fn occurrence(token: &str, hold: Duration, run: &str) -> Occurrence {
    Occurrence::new(token, hold, run)
}

/// What `asking` the lock answers, asked again while the pool lends it no connection: a
/// process held up spends the pool's second on the dial alone.
async fn once_lent<T>(asking: impl AsyncFn() -> Result<T, OccurrenceLockError>) -> T {
    let lent_by = Instant::now() + WITHIN;
    loop {
        match asking().await {
            Ok(answered) => return answered,
            Err(refused) => assert!(
                refused.to_string().contains("the pool lent no connection")
                    && Instant::now() < lent_by,
                "the pool lends a connection of its own: {refused}"
            ),
        }
    }
}

/// The row a claim on `token` wrote: who claimed it, the run, and the
/// milliseconds left of its hold on the database's clock.
async fn row(db: &DatabaseConnection, token: &str) -> Option<(String, String, i64)> {
    db.query_one_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT claimed_by, run, \
         (EXTRACT(EPOCH FROM expires_at - now()) * 1000)::bigint AS left_ms \
         FROM nestrs_schedule_claims WHERE token = $1",
        [token.to_owned().into()],
    ))
    .await
    .expect("read the claim")
    .map(|row| {
        (
            row.try_get::<String>("", "claimed_by").expect("claimed_by"),
            row.try_get::<String>("", "run").expect("run"),
            row.try_get::<i64>("", "left_ms").expect("left_ms"),
        )
    })
}

async fn tokens(db: &DatabaseConnection) -> Vec<String> {
    db.query_all_raw(Statement::from_string(
        DbBackend::Postgres,
        "SELECT token FROM nestrs_schedule_claims ORDER BY token",
    ))
    .await
    .expect("read the claims")
    .iter()
    .map(|row| row.try_get::<String>("", "token").expect("a token"))
    .collect()
}

/// The first claim on an occurrence wins and every later one loses while it is
/// held; the row is keyed by the port's token verbatim, records the holder and
/// the run, and ends with its hold; another occurrence is a row of its own.
#[tokio::test]
async fn the_first_claim_wins_and_the_row_is_the_whole_claim() {
    let database = claims_database().await;
    let db = database.connection();
    let lock = lock_on(&database);
    let token = "probe:ClaimProbe:hold:1000";
    let first = occurrence(token, Duration::from_secs(30), "run-a");

    assert!(
        !lock.claimed(token).await.expect("Postgres answers"),
        "nobody holds an occurrence before its first claim"
    );
    assert_eq!(
        lock.claim(&first).await.expect("Postgres answers"),
        OccurrenceClaim::Claimed
    );
    assert!(lock.claimed(token).await.expect("Postgres answers"));
    assert_eq!(
        lock.claim(&occurrence(token, Duration::from_secs(30), "run-b"))
            .await
            .expect("Postgres answers"),
        OccurrenceClaim::ClaimedElsewhere,
        "a claim on an occurrence already claimed loses"
    );
    let (holder, run, left) = row(&db, token).await.expect("the claim is a row");
    assert!(!holder.is_empty(), "the claim records its process");
    assert_eq!(
        run, "run-a",
        "the claim records its winner's run, never a later claimer's"
    );
    assert!(
        (1..=30_000).contains(&left),
        "the claim ends with its hold: {left} ms left"
    );
    assert_eq!(
        lock.claim(&occurrence(
            "probe:ClaimProbe:hold:2000",
            Duration::from_secs(30),
            "run-b"
        ))
        .await
        .expect("Postgres answers"),
        OccurrenceClaim::Claimed,
        "the next occurrence is a row of its own"
    );
    assert_eq!(
        tokens(&db).await,
        ["probe:ClaimProbe:hold:1000", "probe:ClaimProbe:hold:2000"]
    );
}

/// Many replicas claiming one occurrence at once: exactly one wins, every
/// other loses, none fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_many_replicas_claiming_one_occurrence_at_once_exactly_one_wins() {
    let database = claims_database().await;
    let claims = sixteen_claiming(&database.connection(), "probe:RaceProbe:sweep:1000");
    assert_exactly_one_won(&claims.join_all().await);
}

/// A pool on `database` lending up to sixteen connections, its sessions opened
/// after whatever the test set on the database.
async fn wide_pool(database: &EphemeralDatabase) -> DatabaseConnection {
    let mut options = crate::harness::options(database.url().to_owned());
    options.max_connections(16);
    sea_orm::Database::connect(options)
        .await
        .expect("a pool of sixteen connections")
}

/// A transaction holding a row for `token` it has not committed: every claim
/// on `token` waits on it until it ends.
async fn uncommitted_claim(db: &DatabaseConnection, token: &str) -> DatabaseTransaction {
    let blocking = db.begin().await.expect("a transaction of the test's own");
    blocking
        .execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "INSERT INTO nestrs_schedule_claims (token, claimed_by, run, expires_at) \
             VALUES ($1, 'blocker', 'blocker', now() + interval '1 minute')",
            [token.into()],
        ))
        .await
        .expect("the blocking row");
    blocking
}

/// The sessions on the test's database waiting on a lock.
async fn waiting_on_a_lock(db: &DatabaseConnection) -> i64 {
    db.query_one_raw(Statement::from_string(
        DbBackend::Postgres,
        "SELECT count(*) AS waiting FROM pg_stat_activity \
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
    ))
    .await
    .expect("Postgres answers")
    .and_then(|row| row.try_get::<i64>("", "waiting").ok())
    .expect("a count")
}

/// Set `database`'s default isolation to `SERIALIZABLE`, for every session
/// opened after.
async fn make_serializable(database: &EphemeralDatabase) {
    database
        .connection()
        .execute_unprepared(
            "DO $$ BEGIN EXECUTE format('ALTER DATABASE %I SET default_transaction_isolation \
             = serializable', current_database()); END $$",
        )
        .await
        .expect("the database's owner sets its default isolation");
}

/// A pool of sixteen connections on `database`, whose default isolation it sets
/// to `SERIALIZABLE` first, so every session the pool opens takes it.
async fn serializable_pool(database: &EphemeralDatabase) -> DatabaseConnection {
    make_serializable(database).await;
    let serializable = wide_pool(database).await;
    let isolation = serializable
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT current_setting('transaction_isolation') AS isolation",
        ))
        .await
        .expect("Postgres answers")
        .expect("a row")
        .try_get::<String>("", "isolation")
        .expect("the isolation");
    assert_eq!(isolation, "serializable");
    serializable
}

/// Sixteen replicas, each a lock of its own on `pool`, claiming `token` at
/// once: each answer, an error printed whole.
fn sixteen_claiming(
    pool: &DatabaseConnection,
    token: &'static str,
) -> tokio::task::JoinSet<Result<OccurrenceClaim, String>> {
    let mut claims = tokio::task::JoinSet::new();
    for replica in 0..16 {
        let lock = Arc::new(SeaOrmOccurrenceLock::new(pool.clone()));
        claims.spawn(claiming(lock, token, format!("run-{replica}")));
    }
    claims
}

/// `lock`'s claim on `token` for `run`: its answer, an error printed whole.
async fn claiming(
    lock: Arc<SeaOrmOccurrenceLock>,
    token: &'static str,
    run: impl Into<String>,
) -> Result<OccurrenceClaim, String> {
    lock.claim(&occurrence(token, Duration::from_secs(30), &run.into()))
        .await
        .map_err(|err| nest_rs_testing::printed(&err))
}

/// One answer `Claimed`, every other `ClaimedElsewhere`, none an error.
fn assert_exactly_one_won(answers: &[Result<OccurrenceClaim, String>]) {
    let failed: Vec<_> = answers.iter().filter(|answer| answer.is_err()).collect();
    assert!(failed.is_empty(), "{failed:?}");
    let won = answers
        .iter()
        .filter(|answer| **answer == Ok(OccurrenceClaim::Claimed))
        .count();
    assert_eq!(
        (won, answers.len() - won),
        (1, answers.len() - 1),
        "{answers:?}"
    );
}

/// Many replicas claiming one occurrence at once on a database whose default
/// isolation is `SERIALIZABLE`. A row another session inserted and has not
/// committed holds all sixteen claims waiting, each on a snapshot taken before;
/// it rolls back, one claim inserts, and Postgres refuses every other, which
/// would conflict with a row committed after its snapshot (`40001`). The lock
/// asks again on a fresh one, which sees the winner's row: exactly one wins,
/// fifteen lose, none fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_many_replicas_claiming_at_once_under_serializable_isolation_exactly_one_wins() {
    const TOKEN: &str = "probe:SerializableRace:sweep:1000";
    let database = claims_database().await;
    let db = database.connection();
    let serializable = serializable_pool(&database).await;

    let blocking = uncommitted_claim(&db, TOKEN).await;
    let claims = sixteen_claiming(&serializable, TOKEN);
    nest_rs_testing::wait_for(WITHIN, || async { waiting_on_a_lock(&db).await == 16 }).await;
    blocking.rollback().await.expect("the blocking row goes");

    assert_exactly_one_won(&claims.join_all().await);
}

/// The same race, with a lapsed claim every waiting claim's snapshot still
/// holds, which another session deletes and commits meanwhile: each claim's
/// prune then meets a row deleted after its snapshot (`40001`), and an answer
/// asked again can meet another behind a peer's claim in flight. The lock asks
/// as long as its wait allows, each refusal a transaction another committed:
/// exactly one wins, fifteen lose, none fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_serializable_race_whose_prune_meets_a_row_deleted_meanwhile_still_answers_every_claim() {
    const TOKEN: &str = "probe:SerializablePrune:sweep:1000";
    const LAPSED: &str = "probe:SerializablePrune:sweep:0";
    let database = claims_database().await;
    let db = database.connection();
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "INSERT INTO nestrs_schedule_claims (token, claimed_by, run, expires_at) \
         VALUES ($1, 'lapsed', 'lapsed', now() - interval '1 minute')",
        [LAPSED.into()],
    ))
    .await
    .expect("a lapsed claim");
    let serializable = serializable_pool(&database).await;

    let blocking = uncommitted_claim(&db, TOKEN).await;
    let claims = sixteen_claiming(&serializable, TOKEN);
    nest_rs_testing::wait_for(WITHIN, || async { waiting_on_a_lock(&db).await == 16 }).await;
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "DELETE FROM nestrs_schedule_claims WHERE token = $1",
        [LAPSED.into()],
    ))
    .await
    .expect("another session deletes the lapsed claim");
    blocking.rollback().await.expect("the blocking row goes");

    assert_exactly_one_won(&claims.join_all().await);
}

/// A claim refused as a serialization failure near the end of its wait, then
/// asked again behind a lock another session holds on the table, is given up
/// within what its wait has left — before Postgres would cancel it at its own
/// bound (`57014`) — and its connection with it: the next question gets a
/// connection of its own at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claim_asked_again_is_given_up_within_what_its_wait_left_its_connection_closed() {
    for _ in 0..5 {
        // Postgres counts its bound on a clock of its own: a round this process was
        // held up in says nothing.
        if let Some(given_up) = given_up_asked_again().await {
            assert!(
                given_up.contains("Postgres did not answer within 4000ms"),
                "{given_up}"
            );
            assert!(!given_up.contains("57014"), "{given_up}");
            return;
        }
    }
    panic!("the machine held every round up");
}

/// What such a claim is refused with, `None` where this process was held up past
/// the second Postgres's bound leaves on either side.
async fn given_up_asked_again() -> Option<String> {
    const TOKEN: &str = "probe:RetryBound:sweep:1000";
    let database = claims_database().await;
    let db = database.connection();
    make_serializable(&database).await;
    let pool = pool_pinged_never_at(database.url().to_owned(), Duration::from_secs(3)).await;
    let lock = Arc::new(SeaOrmOccurrenceLock::new(pool.clone()));
    assert!(
        !lock
            .claimed("probe:RetryBound:sweep:0")
            .await
            .expect("Postgres answers")
    );
    // A connection handed back is asked whether it answers before it is idle.
    nest_rs_testing::wait_until(WITHIN, || {
        pool.get_postgres_connection_pool().num_idle() == 1
    })
    .await;

    let blocking = uncommitted_claim(&db, TOKEN).await;
    let asked_at = tokio::time::Instant::now();
    let claim = tokio::spawn(claiming(Arc::clone(&lock), TOKEN, "run"));
    nest_rs_testing::wait_for(WITHIN, || async { waiting_on_a_lock(&db).await == 1 }).await;
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let share = {
        let db = Arc::clone(&db);
        tokio::spawn(async move {
            let holding = db.begin().await.expect("a transaction of the test's own");
            holding
                .execute_unprepared("LOCK TABLE nestrs_schedule_claims IN SHARE MODE")
                .await
                .expect("the table, shared");
            released.await.ok();
            holding.rollback().await.expect("the table, free");
        })
    };
    nest_rs_testing::wait_for(WITHIN, || async {
        claim.is_finished() || waiting_on_a_lock(&db).await == 2
    })
    .await;
    // Two of the lock's four seconds, short of Postgres's three for one statement.
    tokio::time::sleep_until(asked_at + Duration::from_secs(2)).await;
    blocking
        .commit()
        .await
        .expect("the row another session claimed");
    if asked_at.elapsed() > Duration::from_millis(2_500) {
        return None;
    }

    let given_up = claim
        .await
        .expect("the claim's task")
        .expect_err("a claim asked again past its wait is given up");
    if asked_at.elapsed() > Duration::from_millis(4_500) {
        return None;
    }
    nest_rs_testing::wait_until(WITHIN, || pool.get_postgres_connection_pool().size() == 0).await;
    assert!(!once_lent(async || lock.claimed("probe:RetryBound:sweep:2000").await).await);
    release.send(()).ok();
    share.await.expect("the session sharing the table");
    Some(given_up)
}

/// One lock asked many overrun questions at once — the scheduler asks up to a
/// hundred together — has four in flight, so they never hold more of the app's
/// pool than that: with ten questions held behind a lock another session took
/// on the table, four wait in Postgres and the rest wait for them, while a
/// claim, which takes no slot, still reaches Postgres; once the table is free,
/// every question is answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_lock_has_four_overrun_questions_in_flight_and_a_claim_passes_them() {
    const TOKEN: &str = "probe:CappedLock:sweep:1000";
    let database = claims_database().await;
    let db = database.connection();
    let lock = Arc::new(SeaOrmOccurrenceLock::new(wide_pool(&database).await));
    let closed = db.begin().await.expect("a transaction of the test's own");
    closed
        .execute_unprepared("LOCK TABLE nestrs_schedule_claims IN ACCESS EXCLUSIVE MODE")
        .await
        .expect("the table, locked");
    let mut questions = tokio::task::JoinSet::new();
    for _ in 0..10 {
        let lock = Arc::clone(&lock);
        questions.spawn(async move {
            lock.claimed(TOKEN)
                .await
                .map_err(|err| nest_rs_testing::printed(&err))
        });
    }
    nest_rs_testing::wait_for(WITHIN, || async { waiting_on_a_lock(&db).await >= 4 }).await;
    // What a fifth question would need to reach Postgres, were it sent.
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(waiting_on_a_lock(&db).await, 4);
    let claim = tokio::spawn(claiming(Arc::clone(&lock), TOKEN, "run"));
    nest_rs_testing::wait_for(WITHIN, || async { waiting_on_a_lock(&db).await == 5 }).await;
    closed.rollback().await.expect("the table, free");

    assert_eq!(
        claim.await.expect("the claim's task"),
        Ok(OccurrenceClaim::Claimed)
    );
    let answers = questions.join_all().await;
    assert!(answers.iter().all(|answer| answer.is_ok()), "{answers:?}");
}

/// A claim lasts its hold and no longer: once it ends, `claimed` answers
/// `false` and the occurrence can be claimed again, as a Redis key expiring.
#[tokio::test]
async fn a_claim_lapses_with_its_hold() {
    let database = claims_database().await;
    let db = database.connection();
    let lock = lock_on(&database);
    let token = "probe:LapseProbe:sweep:1000";
    assert_eq!(
        lock.claim(&occurrence(token, Duration::from_millis(300), "run-a"))
            .await
            .expect("Postgres answers"),
        OccurrenceClaim::Claimed
    );
    tokio::time::sleep(Duration::from_millis(600)).await;

    assert!(
        !lock.claimed(token).await.expect("Postgres answers"),
        "a claim whose hold ended is held by nobody"
    );
    assert_eq!(
        lock.claim(&occurrence(token, Duration::from_secs(30), "run-b"))
            .await
            .expect("Postgres answers"),
        OccurrenceClaim::Claimed,
        "a lapsed claim is no claim"
    );
    let (_, run, _) = row(&db, token).await.expect("the new claim is a row");
    assert_eq!(run, "run-b");
}

/// A hold under a millisecond is held one: a claim sent as none would lapse
/// as it is written, and every replica would win it.
#[tokio::test]
async fn a_claim_held_under_a_millisecond_is_held_one() {
    let database = claims_database().await;
    let db = database.connection();
    let token = "probe:HoldProbe:brief:1000";
    assert_eq!(
        lock_on(&database)
            .claim(&occurrence(token, Duration::from_micros(500), "run"))
            .await
            .expect("Postgres answers"),
        OccurrenceClaim::Claimed
    );
    let held: i64 = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT (EXTRACT(EPOCH FROM expires_at - claimed_at) * 1000)::bigint AS held_ms \
             FROM nestrs_schedule_claims WHERE token = $1",
            [token.to_owned().into()],
        ))
        .await
        .expect("read the claim")
        .expect("the claim is a row")
        .try_get("", "held_ms")
        .expect("its hold");
    assert_eq!(held, 1, "a sub-millisecond hold is held a millisecond");
}

/// A hold past what Postgres's clock holds is held the longest it does,
/// rather than refused as an interval out of range.
#[tokio::test]
async fn a_claim_held_past_postgres_range_is_held_the_longest_it_holds() {
    let database = claims_database().await;
    let db = database.connection();
    let lock = lock_on(&database);
    let token = "probe:HoldProbe:endless:1000";
    assert_eq!(
        lock.claim(&occurrence(token, Duration::MAX, "run"))
            .await
            .expect("Postgres answers a hold past its range"),
        OccurrenceClaim::Claimed
    );
    assert!(lock.claimed(token).await.expect("Postgres answers"));
    let far: bool = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT expires_at > now() + interval '8000 years' AS far \
             FROM nestrs_schedule_claims WHERE token = $1",
            [token.to_owned().into()],
        ))
        .await
        .expect("read the claim")
        .expect("the claim is a row")
        .try_get("", "far")
        .expect("a boolean");
    assert!(far, "the claim is held to the end of Postgres's calendar");
}

/// Claims whose hold ended are pruned by the claims that follow, so the table
/// never fills; one still held is kept.
#[tokio::test]
async fn a_claim_prunes_the_claims_whose_hold_ended() {
    let database = claims_database().await;
    let db = database.connection();
    let lock = lock_on(&database);
    for instant in [1000, 2000] {
        lock.claim(&occurrence(
            &format!("probe:PruneProbe:sweep:{instant}"),
            Duration::from_millis(200),
            "run",
        ))
        .await
        .expect("Postgres answers");
    }
    lock.claim(&occurrence(
        "probe:PruneProbe:held:1000",
        Duration::from_secs(30),
        "run",
    ))
    .await
    .expect("Postgres answers");
    tokio::time::sleep(Duration::from_millis(500)).await;

    lock.claim(&occurrence(
        "probe:PruneProbe:sweep:3000",
        Duration::from_secs(30),
        "run",
    ))
    .await
    .expect("Postgres answers");
    assert_eq!(
        tokens(&db).await,
        ["probe:PruneProbe:held:1000", "probe:PruneProbe:sweep:3000"]
    );
}

/// A store that cannot answer fails the claim — the scheduler then skips the
/// occurrence — and its error says the SQLSTATE, never the token it carried.
#[tokio::test]
async fn a_claim_postgres_refuses_is_an_error_naming_no_value() {
    let database = claims_database().await;
    let db = database.connection();
    db.execute_unprepared("DROP TABLE nestrs_schedule_claims")
        .await
        .expect("drop the claims table");
    let token = "probe:SecretTasks:sweep:1000";
    let refused = lock_on(&database)
        .claim(&occurrence(token, Duration::from_secs(30), "run"))
        .await
        .expect_err("a claim Postgres refused is no claim");
    let printed = nest_rs_testing::printed(&refused);
    assert!(printed.contains("42P01"), "{printed}");
    assert!(!printed.contains("SecretTasks"), "{printed}");
}

/// A claim made from inside a unit whose transaction rolls back commits on the
/// pool all the same, and is seen outside the unit before it ends: the lock
/// never joins a caller's transaction.
#[tokio::test]
async fn a_claim_commits_on_the_pool_whatever_the_unit_around_it_does() {
    let app = TestApp::builder()
        .module::<SeaOrmDatabaseModule>()
        .ephemeral_database::<ClaimsMigrator>()
        .build()
        .await
        .expect("the binding boots over its own database");
    let db = app
        .container()
        .get::<DatabaseConnection>()
        .expect("the app's pool");
    let lock = SeaOrmOccurrenceLock::new((*db).clone());
    let binding = app
        .container()
        .get_dyn::<dyn UnitOfWork>()
        .expect("the binding");
    let unit = nest_rs_core::__private::declare_unit(
        "nest-rs-schedule",
        "nest_rs::schedule",
        nest_rs_core::operation_log::Kind::Internal,
        "schedule.tick",
    );
    let observer = Arc::clone(&db);
    let outcome = run_unit(
        Some(&binding),
        UnitSpec::new(unit, ExecutorScope::Job, TransactionPolicy::PerUnit),
        async {
            nest_rs_seaorm::__private::current_executor()
                .expect("the unit's executor")
                .execute_unprepared(
                    "INSERT INTO nestrs_schedule_claims (token, claimed_by, run, expires_at) \
                     VALUES ('probe:UnitProbe:written:1', 'unit', 'unit', now())",
                )
                .await
                .expect("the unit's transaction writes");
            let claimed = lock
                .claim(&occurrence(
                    "probe:UnitProbe:sweep:1",
                    Duration::from_secs(30),
                    "run",
                ))
                .await
                .expect("Postgres answers");
            assert_eq!(claimed, OccurrenceClaim::Claimed);
            assert!(
                row(&observer, "probe:UnitProbe:sweep:1").await.is_some(),
                "the claim is committed before the unit ends"
            );
            Err::<(), ()>(())
        },
        Result::is_ok,
        |_| Err(()),
    )
    .await;
    assert!(outcome.is_err(), "the unit rolled back");
    assert_eq!(
        tokens(&db).await,
        ["probe:UnitProbe:sweep:1"],
        "the unit's own write rolled back, the claim stayed"
    );
    app.close().await;
}

/// A claim whose answer never comes — Postgres ran it, the peer then fell
/// silent for good — is given up within the pool's budgets, and recorded as the
/// timeout it was, and its connection with it: the next claim gets a connection
/// of its own rather than waiting on one the pool still asks whether it answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_whose_answer_never_comes_gives_its_connection_up_with_it() {
    let database = claims_database().await;
    let double = PostgresDouble::start(&database).await;
    let pool = pool_pinged_never(&double, &database).await;
    let lock = SeaOrmOccurrenceLock::new(pool.clone());
    let hold = Duration::from_secs(60);
    assert_eq!(
        lock.claim(&occurrence("probe:SilentProbe:sweep:1000", hold, "run"))
            .await
            .expect("Postgres answers through the double"),
        OccurrenceClaim::Claimed
    );
    // A connection handed back is asked whether it answers before it is idle.
    nest_rs_testing::wait_until(WITHIN, || {
        pool.get_postgres_connection_pool().num_idle() == 1
    })
    .await;

    crate::statements::record_operations();
    double.set(Relay::Discarding);
    let given_up = lock
        .claim(&occurrence("probe:SilentProbe:sweep:2000", hold, "run"))
        .await
        .expect_err("a claim whose answer never comes is given up");
    assert_eq!(
        crate::statements::recorded_outcomes(),
        [(Some("timeout".to_owned()), None)],
        "a claim given up at the lock's own wait is one operation, timed out, with no status code"
    );
    double.set(Relay::Through);
    let printed = nest_rs_testing::printed(&given_up);
    assert!(
        printed.contains("Postgres did not answer within 2000ms"),
        "{printed}"
    );
    nest_rs_testing::wait_until(WITHIN, || pool.get_postgres_connection_pool().size() == 0).await;
    let next = occurrence("probe:SilentProbe:sweep:3000", hold, "run");
    assert_eq!(
        once_lent(async || lock.claim(&next).await).await,
        OccurrenceClaim::Claimed
    );
    assert!(
        row(&database.connection(), "probe:SilentProbe:sweep:2000")
            .await
            .is_some(),
        "Postgres ran the claim whose answer never came"
    );
}

/// A claim its caller stops waiting on before the lock's own wait is past (the
/// scheduler, at the instant the occurrence goes stale or at shutdown) gives
/// its connection up as one the lock gave up itself: the pool lends the next
/// claim a connection of its own, and is recorded as a call its caller
/// cancelled, with no failure.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_its_caller_drops_unanswered_gives_its_connection_up_with_it() {
    let database = claims_database().await;
    let double = PostgresDouble::start(&database).await;
    // A statement bound of `WITHIN`: the lock's own wait outlasts every wait below.
    let pool = pool_pinged_never_bounded(&double, &database, WITHIN).await;
    let lock = SeaOrmOccurrenceLock::new(pool.clone());
    let hold = Duration::from_secs(60);
    assert_eq!(
        lock.claim(&occurrence("probe:DroppedProbe:sweep:1000", hold, "run"))
            .await
            .expect("Postgres answers through the double"),
        OccurrenceClaim::Claimed
    );
    nest_rs_testing::wait_until(WITHIN, || {
        pool.get_postgres_connection_pool().num_idle() == 1
    })
    .await;

    crate::statements::record_operations();
    double.set(Relay::Discarding);
    let token = "probe:DroppedProbe:sweep:2000";
    let dropped = occurrence(token, hold, "run");
    let observer = database.connection();
    let mut claiming = lock.claim(&dropped);
    tokio::select! {
        answered = &mut claiming => panic!("a claim whose answer is discarded answered: {answered:?}"),
        () = nest_rs_testing::wait_for(WITHIN, || {
            let observer = Arc::clone(&observer);
            async move { row(&observer, token).await.is_some() }
        }) => {}
    }
    drop(claiming);
    assert_eq!(
        crate::statements::recorded_outcomes(),
        [(None, None)],
        "a claim its caller dropped is one operation, recorded with no failure"
    );
    double.set(Relay::Through);

    // Closed and its permit returned: an order, where the next claim's one-second
    // acquire would be a margin.
    nest_rs_testing::wait_until(WITHIN, || pool.get_postgres_connection_pool().size() == 0).await;
    let next = occurrence("probe:DroppedProbe:sweep:3000", hold, "run");
    assert_eq!(
        once_lent(async || lock.claim(&next).await).await,
        OccurrenceClaim::Claimed
    );
}

/// A claim and an overrun question are each one statement on the wire, and
/// recorded once as a client operation, as any statement the pool sends.
#[tokio::test]
async fn each_statement_the_lock_sends_is_recorded_once_as_a_client_operation() {
    let database = claims_database().await;
    let lock = lock_on(&database);
    let token = "probe:RecordedProbe:sweep:1000";
    crate::statements::record_operations();
    lock.claim(&occurrence(token, Duration::from_secs(30), "run"))
        .await
        .expect("Postgres answers");
    assert!(lock.claimed(token).await.expect("Postgres answers"));
    assert_eq!(
        crate::statements::recorded(),
        ["INSERT nestrs_schedule_claims", "SELECT"]
    );
    assert_eq!(
        crate::statements::recorded_outcomes(),
        [(None, None), (None, None)]
    );
}

/// A claim the pool lends no connection sends nothing, so it records nothing:
/// the wait for a connection is no statement's, and its refusal says it was
/// never sent: Postgres holds no row for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_claim_the_pool_lends_no_connection_says_it_was_never_sent_and_records_no_operation() {
    let database = claims_database().await;
    let double = PostgresDouble::start(&database).await;
    let pool = pool_pinged_never(&double, &database).await;
    let lock = SeaOrmOccurrenceLock::new(pool.clone());
    let held = pool
        .get_postgres_connection_pool()
        .acquire()
        .await
        .expect("the pool's one connection");
    crate::statements::record_operations();
    let refused = lock
        .claim(&occurrence(
            "probe:UnlentProbe:sweep:1000",
            Duration::from_secs(60),
            "run",
        ))
        .await
        .expect_err("a pool whose one connection is held lends the claim none");
    assert_eq!(
        crate::statements::recorded_outcomes(),
        Vec::<(Option<String>, Option<String>)>::new()
    );
    let printed = nest_rs_testing::printed(&refused);
    assert!(
        printed.contains(
            "the statement was not sent within 1000ms, the pool's connection budget: the pool \
             lent no connection, so nothing ran"
        ),
        "{printed}"
    );
    assert!(
        row(&database.connection(), "probe:UnlentProbe:sweep:1000")
            .await
            .is_none(),
        "Postgres ran nothing for a claim never sent"
    );
    drop(held);
}
