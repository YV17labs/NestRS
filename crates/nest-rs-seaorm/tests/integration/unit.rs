//! Covers `src/unit.rs` under the HTTP edge: SeaORM's unit of work waits for
//! the work a request held for its commit until the request's deadline, never
//! past it, and lets it run on; and no handle a unit installs downcasts, through
//! the port's reader, to an executor a service could run a statement on. And,
//! over a Postgres double, what a unit and an atomic block on the pool
//! (`src/atomic.rs`) tell their caller of a `COMMIT`, and what runs after it.

use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use nest_rs_core::__private::find_in_chain;
use nest_rs_core::module;
use nest_rs_database::__private::run_unit_bounded;
use nest_rs_database::{
    AtomicError, ExecutorScope, TransactionPolicy, UnhonouredError, UnitOfWork, UnitSpec,
    after_commit, atomic, current_executor, run_unit,
};
use nest_rs_http::StatusCode;
use nest_rs_http::{HttpConfig, HttpModule, controller, routes};
use nest_rs_seaorm::__private::SeaOrmExecutor;
use nest_rs_seaorm::{SeaOrmConfig, SeaOrmDatabaseModule, SeaOrmUnitOfWork, ServiceError};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::{CapturedEvent, LogCapture, TestApp, wait_until};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::Reply;

/// Whether the work the request held for its commit ran.
static LISTENED: AtomicBool = AtomicBool::new(false);

#[controller(path = "/probe")]
struct ProbeController;

async fn listen() {
    tokio::time::sleep(Duration::from_secs(2)).await;
    LISTENED.store(true, Ordering::SeqCst);
}

#[routes]
impl ProbeController {
    #[post("/")]
    #[public]
    async fn write(&self) -> StatusCode {
        after_commit(listen()).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        StatusCode::CREATED
    }

    /// On the pool, in an atomic block of its own.
    #[get("/")]
    #[public]
    async fn read(&self) -> StatusCode {
        let block = atomic(async {
            after_commit(listen()).await;
            Ok::<_, AtomicError>(StatusCode::OK)
        });
        block.await.expect("a block that sends nothing settles")
    }
}

#[module(
    imports = [
        HttpModule::for_root(HttpConfig {
            request_timeout: Some(Duration::from_secs(1)),
            ..HttpConfig::default()
        }),
        SeaOrmDatabaseModule,
    ],
    providers = [ProbeController],
)]
struct ProbeModule;

#[tokio::test(start_paused = true)]
async fn a_request_whose_listener_outlives_its_timeout_is_answered_at_the_deadline() {
    let app = TestApp::builder()
        .provide(DatabaseConnection::default())
        .provide(SeaOrmConfig::default())
        .module::<ProbeModule>()
        .build()
        .await
        .expect("the binding boots over a seeded pool");

    for (asked, answered) in [
        (app.http().post("/probe"), StatusCode::CREATED),
        (app.http().get("/probe"), StatusCode::OK),
    ] {
        LISTENED.store(false, Ordering::SeqCst);
        let started = Instant::now();
        asked.send().await.assert_status(answered);
        assert_eq!(
            started.elapsed(),
            Duration::from_secs(1),
            "the listener was waited for until the deadline, and no longer"
        );
        assert!(
            !LISTENED.load(Ordering::SeqCst),
            "it runs on past the answer"
        );
        nest_rs_testing::wait_until(Duration::from_secs(5), || LISTENED.load(Ordering::SeqCst))
            .await;
    }
}

#[controller(path = "/posted")]
struct PostedController;

#[routes]
impl PostedController {
    /// A block that commits, then a call that outlives the request.
    #[get("/then")]
    #[public]
    async fn then(&self) -> StatusCode {
        posted(true).await.expect("its commit is answered");
        std::future::pending().await
    }

    /// The same, the call beside the block.
    #[get("/beside")]
    #[public]
    async fn beside(&self) -> StatusCode {
        let (answered, status) = tokio::join!(posted(true), std::future::pending());
        answered.expect("its commit is answered");
        status
    }
}

#[module(
    imports = [
        HttpModule::for_root(HttpConfig {
            request_timeout: Some(Duration::from_secs(1)),
            ..HttpConfig::default()
        }),
        SeaOrmDatabaseModule,
    ],
    providers = [PostedController],
)]
struct PostedModule;

/// A `503` with `Retry-After` invites a client to send again what the request committed.
#[tokio::test]
async fn a_safe_request_cut_over_what_its_block_committed_invites_no_retry() {
    let (db, _root) = double(|_| Reply::Done).await;
    let app = TestApp::builder()
        .provide(db)
        .provide(SeaOrmConfig::default())
        .module::<PostedModule>()
        .build()
        .await
        .expect("the binding boots over a seeded pool");
    for path in ["/posted/then", "/posted/beside"] {
        let answered = app.http().get(path).send().await;
        answered.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
        assert!(answered.0.headers().get("retry-after").is_none(), "{path}");
    }
}

/// Whether what the running unit's handle holds downcasts, through the port's
/// reader, to a type a service can name — the executor, or sea-orm's own pool
/// or transaction: one it could run an unfiltered statement on.
fn reachable() -> bool {
    let handle = current_executor().expect("the handler runs in a unit");
    let held = handle.holds();
    held.downcast_ref::<SeaOrmExecutor>().is_some()
        || held.downcast_ref::<DatabaseConnection>().is_some()
        || held
            .downcast_ref::<sea_orm::DatabaseTransaction>()
            .is_some()
}

/// [`reachable`] inside an atomic block of the running unit.
async fn reachable_in_a_block() -> bool {
    atomic(async { Ok::<_, AtomicError>(reachable()) })
        .await
        .expect("a block that sends nothing settles")
}

/// What the work a write held for its commit read.
static HELD: Mutex<Option<bool>> = Mutex::new(None);

#[controller(path = "/sealed")]
struct SealedController;

#[routes]
impl SealedController {
    #[get("/")]
    #[public]
    async fn read(&self) -> String {
        format!("{} {}", reachable(), reachable_in_a_block().await)
    }

    #[post("/")]
    #[public]
    async fn write(&self) -> String {
        nest_rs_database::after_commit(async {
            *HELD.lock().unwrap() = Some(reachable());
        })
        .await;
        format!("{} {}", reachable(), reachable_in_a_block().await)
    }
}

#[module(
    imports = [HttpModule, SeaOrmDatabaseModule],
    providers = [SealedController],
)]
struct SealedModule;

#[tokio::test]
async fn no_handle_a_unit_installs_downcasts_to_an_executor_a_service_can_name() {
    let app = TestApp::builder()
        .provide(DatabaseConnection::default())
        .provide(SeaOrmConfig::default())
        .module::<SealedModule>()
        .build()
        .await
        .expect("the binding boots over a seeded pool");

    app.http()
        .get("/sealed")
        .send()
        .await
        .assert_text("false false")
        .await;
    app.http()
        .post("/sealed")
        .send()
        .await
        .assert_text("false false")
        .await;
    assert_eq!(
        *HELD.lock().unwrap(),
        Some(false),
        "the pool held work runs on is sealed too"
    );
}

/// The binding over a Postgres double meeting each statement with what `meets` answers, and the
/// file of the authority it trusts, held while it connects.
async fn binding_on(
    meets: impl Fn(&str) -> Reply + Send + Sync + 'static,
) -> (Arc<dyn UnitOfWork>, tempfile::NamedTempFile) {
    let (db, root) = double(meets).await;
    let config = SeaOrmConfig {
        statement_timeout: Duration::from_secs(1),
        ..SeaOrmConfig::default()
    };
    (Arc::new(SeaOrmUnitOfWork::new(Arc::new(db), &config)), root)
}

/// A pool over a Postgres double meeting its statements with what `meets` answers.
async fn double(
    meets: impl Fn(&str) -> Reply + Send + Sync + 'static,
) -> (DatabaseConnection, tempfile::NamedTempFile) {
    let (url, root) = crate::postgres_double(meets).await;
    let mut options = sea_orm::ConnectOptions::new(url);
    options.connect_lazy(true).sqlx_logging(false);
    let db = sea_orm::Database::connect(options)
        .await
        .expect("a lazy pool dials nothing");
    (db, root)
}

/// What a unit of a job answers over a Postgres double meeting its statements
/// with what `meets` answers, its body succeeding on `Ok`.
pub(crate) async fn job_on(
    policy: TransactionPolicy,
    meets: impl Fn(&str) -> Reply + Send + Sync + 'static,
    body: impl Future<Output = Result<(), ServiceError>> + Send,
) -> Result<(), Option<UnhonouredError>> {
    let (binding, _root) = binding_on(meets).await;
    let spec = UnitSpec::new(nest_rs_core::unit::HOOK, ExecutorScope::Job, policy);
    let body = async { body.await.map_err(|_failed| None) };
    run_unit(Some(&binding), spec, body, Result::is_ok, |why| {
        Err(Some(why))
    })
    .await
}

pub(crate) async fn write() -> Result<(), ServiceError> {
    nest_rs_seaorm::__private::current_executor()
        .expect("a unit runs here")
        .execute_unprepared("INSERT INTO notes DEFAULT VALUES")
        .await?;
    Ok(())
}

/// A block that `writes` or holds work alone, and whose listener runs on past any caller.
async fn posted(writes: bool) -> Result<&'static str, ServiceError> {
    let block = atomic(async {
        if writes {
            write().await?;
        }
        after_commit(std::future::pending()).await;
        Ok("posted")
    });
    block.await
}

/// A double meeting the `COMMIT` alone with `reply`.
pub(crate) fn committing(
    reply: impl Fn() -> Reply + Send + Sync + 'static,
) -> impl Fn(&str) -> Reply + Send + Sync + 'static {
    move |statement| match statement {
        "COMMIT" => reply(),
        _ => Reply::Done,
    }
}

/// An `ERROR` undoes the transaction its `COMMIT` ends; a cancel, a lost server a
/// pooler answers for, a session or a server ending and a connection lost may each
/// come once the commit was made.
#[tokio::test]
async fn a_commit_nothing_vouches_for_is_in_doubt_for_a_unit_and_for_a_block_on_the_pool() {
    for (code, in_doubt, retryable) in [
        (None, true, false),
        (Some(("FATAL", "57P01")), true, false),
        (Some(("FATAL", "57P02")), true, false),
        (Some(("PANIC", "53100")), true, false),
        (Some(("ERROR", "57014")), true, false),
        (Some(("ERROR", "08006")), true, false),
        (Some(("ERROR", "40003")), true, false),
        (Some(("ERROR", "58000")), true, false),
        (Some(("ERROR", "XX000")), true, false),
        (Some(("ERROR", "40001")), false, true),
        (Some(("ERROR", "40P01")), false, true),
        (Some(("ERROR", "23503")), false, false),
        // What a deferred trigger raises.
        (Some(("ERROR", "P0001")), false, false),
    ] {
        let reply = move || match code {
            None => Reply::Lost,
            Some((severity, code)) => {
                Reply::Refused(vec![(b'S', severity), (b'C', code), (b'M', "refused")])
            }
        };

        let logs = LogCapture::install();
        let told = job_on(TransactionPolicy::PerUnit, committing(reply), write())
            .await
            .expect_err("nothing vouches for the commit")
            .expect("the body succeeded");
        assert_eq!(
            told == UnhonouredError::IN_DOUBT,
            in_doubt,
            "{code:?}: {told:?}"
        );
        assert_eq!(told.retryable, retryable, "{code:?}: {told:?}");
        assert_eq!(
            said_in_doubt(&logs),
            in_doubt.then(|| "lifecycle.hook".into())
        );

        let logs = LogCapture::install();
        let told = job_on(TransactionPolicy::Pool, committing(reply), async {
            let met = atomic(write()).await.expect_err("nothing vouches for it");
            let why = find_in_chain::<UnhonouredError>(&met);
            assert_eq!(why == Some(&UnhonouredError::IN_DOUBT), in_doubt, "{met:?}");
            Err(met)
        })
        .await
        .expect_err("the block failed its unit");
        assert_eq!(
            told == Some(UnhonouredError::IN_DOUBT),
            in_doubt,
            "{code:?}"
        );
        assert_eq!(said_in_doubt(&logs), in_doubt.then(|| "atomic".into()));
    }
}

const NOT_CONFIRMED: &str =
    "the transaction's commit was not confirmed; its writes may have landed";

/// The lines of the driver's that tell a doubt.
fn in_doubt_lines(logs: &LogCapture) -> Vec<CapturedEvent> {
    let orm = nest_rs_seaorm::target::ORM;
    let mut said = logs.events_at(tracing::Level::ERROR);
    said.retain(|line| line.target == orm && line.field("outcome").as_deref() == Some("in_doubt"));
    said
}

/// Whose commit the one in-doubt line names: a unit failed over a block's says it no second time.
fn said_in_doubt(logs: &LogCapture) -> Option<String> {
    let said = in_doubt_lines(logs);
    assert!(said.len() < 2, "{said:?}");
    let line = said.first()?;
    assert_eq!(line.message, NOT_CONFIRMED);
    line.field("transport")
}

/// An event announces a fact, and a commit in doubt vouches for none: what waited
/// for it is not run, and the line telling the doubt counts it.
#[tokio::test]
async fn what_waited_for_a_commit_in_doubt_is_counted_where_the_doubt_is_told() {
    let holding = || async {
        write().await?;
        after_commit(async { panic!("nothing vouches for the commit it waits for") }).await;
        Ok::<_, ServiceError>(())
    };
    for policy in [TransactionPolicy::PerUnit, TransactionPolicy::Pool] {
        let logs = LogCapture::install();
        let told = job_on(policy, committing(|| Reply::Lost), async {
            match policy {
                TransactionPolicy::Pool => atomic(holding()).await,
                _ => holding().await,
            }
        })
        .await;
        assert_eq!(told, Err(Some(UnhonouredError::IN_DOUBT)), "{policy:?}");
        let orm = nest_rs_seaorm::target::ORM;
        let line = logs.expect_one(orm, NOT_CONFIRMED);
        assert_eq!(line.field("discarded").as_deref(), Some("1"));
        let denied = "after-commit work discarded: the boundary committed nothing";
        assert!(logs.find(orm, denied).is_empty(), "{policy:?}");
    }
}

/// A `COMMIT` still unanswered at the settle net, a statement's bound and a second,
/// is in doubt to the block as to a unit, and said once.
#[tokio::test]
async fn a_blocks_commit_silent_past_the_net_is_in_doubt() {
    let logs = LogCapture::install();
    let (met, never) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let silent = committing(move || Reply::Held(Arc::clone(&met), Arc::clone(&never)));
    let told = job_on(TransactionPolicy::Pool, silent, atomic(write())).await;
    assert_eq!(told, Err(Some(UnhonouredError::IN_DOUBT)));
    let net = "the unit's commit did not answer within its net; its writes may have landed";
    let said = in_doubt_lines(&logs);
    assert!(
        matches!(&said[..], [line] if line.message == net),
        "{said:?}"
    );
}

/// The caller of the block given up on while its `COMMIT` runs, what the block held
/// for it runs once it landed: for a block of a pool unit, and for one the
/// after-commit work of a unit opens.
#[tokio::test]
async fn what_a_block_on_the_pool_held_runs_though_its_caller_is_cut_as_it_commits() {
    for policy in [TransactionPolicy::Pool, TransactionPolicy::PerUnit] {
        let (met, go) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let ran = Arc::new(AtomicBool::new(false));
        let held = committing({
            let (met, go) = (Arc::clone(&met), Arc::clone(&go));
            move || Reply::Held(Arc::clone(&met), Arc::clone(&go))
        });
        let listened = Arc::clone(&ran);
        let cut = async move {
            let block = atomic(async {
                write().await?;
                after_commit(async move { listened.store(true, Ordering::SeqCst) }).await;
                Ok::<_, ServiceError>(())
            });
            tokio::select! {
                settled = block => panic!("its commit is held: {settled:?}"),
                () = met.notified() => {}
            }
        };
        let told = job_on(policy, held, async {
            match policy {
                TransactionPolicy::Pool => cut.await,
                _ => after_commit(cut).await,
            }
            Ok(())
        })
        .await;
        assert_eq!(told, Ok(()));
        assert!(!ran.load(Ordering::SeqCst), "nothing committed yet");
        go.notify_one();
        wait_until(Duration::from_secs(5), || ran.load(Ordering::SeqCst)).await;
    }
}

/// A block that ran out of its unit's time answers its body, whose own answer may still not come:
/// cut then, by what follows the block or runs beside it, the unit is in doubt, for what the block
/// wrote or held stands. One the database undid leaves nothing to doubt.
#[tokio::test]
async fn a_unit_cut_past_a_block_that_ran_out_of_time_is_in_doubt() {
    #[derive(Clone, Copy, Debug)]
    enum Slow {
        Follows,
        Beside,
    }

    for (slow, writes) in [
        (Slow::Follows, true),
        (Slow::Beside, true),
        (Slow::Follows, false),
    ] {
        let (binding, _root) = binding_on(|_| Reply::Done).await;
        let told = run_unit_bounded(
            Some(&binding),
            UnitSpec::new(
                nest_rs_core::unit::HOOK,
                ExecutorScope::Job,
                TransactionPolicy::Pool,
            ),
            Instant::now() + Duration::from_millis(300),
            async {
                let partner = std::future::pending::<()>();
                let posted = async { posted(writes).await.map_err(|_failed| None) };
                match slow {
                    Slow::Follows => {
                        posted.await?;
                        partner.await;
                    }
                    Slow::Beside => tokio::join!(posted, partner).0.map(drop)?,
                }
                Ok(())
            },
            Result::is_ok,
            |why| Err(Some(why)),
            || Err(None),
        );
        assert_eq!(
            told.await,
            Err(Some(UnhonouredError::IN_DOUBT)),
            "{slow:?} {writes}"
        );
    }

    let refused = || Reply::Refused(vec![(b'S', "ERROR"), (b'C', "40001"), (b'M', "refused")]);
    let (binding, _root) = binding_on(committing(refused)).await;
    let spec = UnitSpec::new(
        nest_rs_core::unit::HOOK,
        ExecutorScope::Job,
        TransactionPolicy::Pool,
    )
    .with_deadline(Instant::now());
    let body = async { atomic(write()).await.map_err(|_failed| None) };
    let told = run_unit(Some(&binding), spec, body, Result::is_ok, |why| {
        Err(Some(why))
    });
    assert_eq!(told.await, Err(None), "nothing it wrote stands");
}

/// A body that gives up on its block itself is not told what the block did, which stands: its unit
/// failing then is in doubt, whether the block wrote or held work alone.
#[tokio::test]
async fn a_unit_that_gave_up_on_its_block_is_in_doubt_until_the_block_answers() {
    // Given up on as what it held runs, or before the task that runs it was scheduled.
    for (writes, at_once) in [(true, false), (false, false), (false, true)] {
        let told = job_on(TransactionPolicy::Pool, |_| Reply::Done, async move {
            let started = Arc::new(Notify::new());
            let running = Arc::clone(&started);
            let block = atomic(async {
                if writes {
                    write().await?;
                }
                after_commit(async move {
                    running.notify_one();
                    std::future::pending::<()>().await;
                })
                .await;
                Ok::<_, ServiceError>(())
            });
            let mut block = pin!(block);
            if at_once {
                let first = std::future::poll_fn(|cx| Poll::Ready(block.as_mut().poll(cx)));
                assert!(first.await.is_pending());
            } else {
                tokio::select! {
                    // Before the block hears its answer, as a deadline may be.
                    biased;
                    () = started.notified() => {}
                    settled = block => panic!("what it held never ends: {settled:?}"),
                }
            }
            Err(ServiceError::internal("the body ran out of time"))
        })
        .await;
        let doubt = Err(Some(UnhonouredError::IN_DOUBT));
        assert_eq!(told, doubt, "writes: {writes}, at once: {at_once}");
    }
    let told = job_on(TransactionPolicy::Pool, |_| Reply::Done, async {
        let block = atomic(async {
            write().await?;
            after_commit(async {}).await;
            Ok::<_, ServiceError>(())
        });
        block.await?;
        Err(ServiceError::internal("what follows the block failed"))
    });
    assert_eq!(
        told.await,
        Err(None),
        "told of its commit, it fails as it says"
    );
}

/// A unit that swallowed a refused statement can only roll back: one whose `ROLLBACK` nothing
/// answers kept nothing all the same, and is worth another run.
#[tokio::test]
async fn a_rollback_nothing_answers_leaves_no_doubt_over_a_swallowed_failure() {
    let clock = StillClock::hold();
    for (policy, retryable) in [
        (TransactionPolicy::PerUnit, Some(true)),
        // Its block says it, and its body fails on it.
        (TransactionPolicy::Pool, None),
    ] {
        let reached = Arc::new(AtomicBool::new(false));
        let rolling = Arc::clone(&reached);
        let meets = move |statement: &str| match statement {
            "ROLLBACK" => {
                rolling.store(true, Ordering::Relaxed);
                Reply::Held(Arc::default(), Arc::default())
            }
            "INSERT INTO notes DEFAULT VALUES" => {
                Reply::Refused(vec![(b'S', "ERROR"), (b'C', "40001"), (b'M', "refused")])
            }
            _ => Reply::Done,
        };
        let swallowed = async {
            write().await.expect_err("it is refused");
            Ok::<_, ServiceError>(())
        };
        let job = job_on(policy, meets, async {
            match policy {
                TransactionPolicy::Pool => {
                    let met = atomic(swallowed).await.expect_err("it is undone");
                    let why = find_in_chain::<UnhonouredError>(&met);
                    assert_ne!(why, Some(&UnhonouredError::IN_DOUBT), "{met:?}");
                    Err(met)
                }
                _ => swallowed.await,
            }
        });
        let told = clock.elapse_once(|| reached.load(Ordering::Relaxed), job);
        let why = told.await.expect_err("nothing it wrote stands");
        assert_eq!(why.map(|why| why.retryable), retryable, "{policy:?}");
    }
}

/// A block on the pool answers what it committed as its unit's time ends, in place of being cut
/// there: a unit whose own timeout is its deadline, a job's, succeeds.
#[tokio::test]
async fn a_block_answers_as_its_units_time_ends_while_what_it_held_runs() {
    let (binding, _root) = binding_on(|_| Reply::Done).await;
    let clock = StillClock::hold();
    let started = Arc::new(AtomicBool::new(false));
    let running = Arc::clone(&started);
    let job = run_unit_bounded(
        Some(&binding),
        UnitSpec::new(
            nest_rs_core::unit::HOOK,
            ExecutorScope::Job,
            TransactionPolicy::Pool,
        ),
        Instant::now() + Duration::from_secs(1),
        async {
            let block = atomic(async {
                write().await?;
                after_commit(async move {
                    running.store(true, Ordering::Relaxed);
                    std::future::pending::<()>().await;
                })
                .await;
                Ok::<_, ServiceError>("posted")
            });
            block.await.map_err(|met| met.to_string())
        },
        Result::is_ok,
        |why| Err(why.to_string()),
        || Err("the job timed out".to_owned()),
    );
    let ready = || started.load(Ordering::Relaxed);
    assert_eq!(clock.elapse_once(ready, job).await, Ok("posted"));
}

/// The server undid all of it with the connection, so a body that swallowed a
/// block's settling is worth another run, as one that swallowed a statement is.
#[tokio::test]
async fn a_connection_lost_as_a_block_settles_is_worth_another_run() {
    let logs = LogCapture::install();
    let lost = |statement: &str| match statement {
        "RELEASE SAVEPOINT nestrs_atomic_1" => Reply::Lost,
        _ => Reply::Done,
    };
    let told = job_on(TransactionPolicy::PerUnit, lost, async {
        write().await?;
        let _swallowed = atomic(write()).await.expect_err("its RELEASE is lost");
        Ok(())
    })
    .await
    .expect_err("nothing the unit wrote stands")
    .expect("the body succeeded");
    assert!(told.retryable, "{told:?}");
    let said = "an atomic block's savepoint could not be settled; its unit cannot commit";
    assert_eq!(logs.find(nest_rs_seaorm::target::ORM, said).len(), 1);
}
