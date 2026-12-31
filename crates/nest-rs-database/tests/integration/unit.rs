//! `run_unit` against bindings written the way a driver writes one: the body
//! runs inside the unit the binding opened, the binding settles on the edge's
//! own outcome, and what it could not honour replaces a success. A binding
//! provided through `provide_unit_of_work` runs every lifecycle hook, and what
//! a binary runs through `App::system_unit`, as a unit of its own.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use nest_rs_core::operation_log::{Kind, Unit};
use nest_rs_core::{
    App, Collecting, ContainerBuilder, ContestedDeclarationError, Continuation, Deadline, Module,
    Registering, RequestContinuation, hooks, injectable, module,
};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{
    AskedRow, ReadableRows, readable_rows, with_executor, with_job_executor,
};
use nest_rs_database::{
    AtomicBlock, BACKEND_REMEDY, Executor, ExecutorScope, HeldPool, Holds, OpenUnit, OutboxKept,
    Settlement, TransactionPolicy, UnhonouredError, UnitOfWork, UnitSpec, UnseenCommit,
    current_executor, current_executor_scope, current_unit_of_work, provide_unit_of_work, run_unit,
};
use nest_rs_testing::LogCapture;

const MESSAGE: Unit =
    nest_rs_core::__private::declare_unit("nest-rs-ws", "nest_rs::ws", Kind::Server, "ws.message");

fn spec(scope: ExecutorScope) -> UnitSpec {
    UnitSpec::new(MESSAGE, scope, TransactionPolicy::PerUnit)
}

/// The handle a stub unit installs, naming the policy it was opened under.
struct Handle(TransactionPolicy);

impl Executor for Handle {
    fn holds(&self) -> Holds<'_> {
        Holds::Pool(self)
    }
}

impl HeldPool for Handle {
    fn transaction(&self) -> Arc<dyn AtomicBlock> {
        unreachable!("no test opens a block on a stub unit")
    }

    fn outbox(&self) -> Option<&dyn OutboxKept> {
        None
    }
}

/// What a stub binding saw: every unit it opened, the deadline each was
/// opened with, and how each was settled.
#[derive(Default)]
struct Seen {
    opened: Vec<(&'static str, ExecutorScope, TransactionPolicy)>,
    deadlines: Vec<Option<tokio::time::Instant>>,
    settled: Vec<bool>,
}

/// A binding that records what it is asked, and settles with `answer`.
struct Stub {
    seen: Arc<Mutex<Seen>>,
    answer: Settlement,
}

impl Stub {
    fn answering(answer: Settlement) -> (Arc<dyn UnitOfWork>, Arc<Mutex<Seen>>) {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let stub = Self {
            seen: Arc::clone(&seen),
            answer,
        };
        (Arc::new(stub), seen)
    }
}

struct StubUnit {
    policy: TransactionPolicy,
    seen: Arc<Mutex<Seen>>,
    answer: Settlement,
    /// Every handle this unit gave out, so its settle can tell one still held.
    handed: Mutex<Vec<Weak<Handle>>>,
}

impl UnitOfWork for Stub {
    fn open(&self, spec: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.opened
            .push((spec.unit.name(), spec.scope, spec.policy));
        seen.deadlines.push(spec.deadline);
        drop(seen);
        Ok(Box::new(StubUnit {
            policy: spec.policy,
            seen: Arc::clone(&self.seen),
            answer: self.answer,
            handed: Mutex::new(Vec::new()),
        }))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

impl OpenUnit for StubUnit {
    fn executor(&self) -> Arc<dyn Executor> {
        let handle = Arc::new(Handle(self.policy));
        self.handed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::downgrade(&handle));
        handle
    }

    fn settle(self: Box<Self>, ok: bool) -> Pin<Box<dyn Future<Output = Settlement> + Send>> {
        // What a driver's escape check reads: a handle the body still held
        // would be one that escaped the unit.
        assert!(
            self.handed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .all(|handle| handle.upgrade().is_none()),
            "the body and its install are dropped before the unit settles",
        );
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .settled
            .push(ok);
        let answer = self.answer;
        Box::pin(async move { answer })
    }
}

fn seen(seen: &Arc<Mutex<Seen>>) -> std::sync::MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(PoisonError::into_inner)
}

#[tokio::test]
async fn with_no_binding_the_body_runs_bare() {
    let ran: Result<(), ()> = run_unit(
        None,
        spec(ExecutorScope::Request),
        async {
            assert!(current_executor().is_none(), "nothing installs an executor");
            assert!(current_unit_of_work().is_none());
            Ok(())
        },
        Result::is_ok,
        |_| Err(()),
    )
    .await;
    assert_eq!(ran, Ok(()));
}

/// The unit's deadline is ambient inside its body, bound or bare, so work
/// there — a resilience policy's retry — can stop before the edge cuts it; a
/// unit nested in another ends by the sooner of the two.
#[tokio::test(start_paused = true)]
async fn the_specs_deadline_is_ambient_in_the_body_bound_or_bare() {
    let read = || async { nest_rs_core::ambient::<Deadline>().map(|deadline| deadline.0) };
    let at = tokio::time::Instant::now() + Duration::from_secs(20);
    let (binding, _) = Stub::answering(Settlement::Settled);
    for unit in [None, Some(&binding)] {
        let seen = run_unit(
            unit,
            spec(ExecutorScope::Request).with_deadline(at),
            read(),
            |_| true,
            |_| None,
        )
        .await;
        assert_eq!(seen, Some(at), "bound: {}", unit.is_some());
        let none = run_unit(
            unit,
            spec(ExecutorScope::Request),
            read(),
            |_| true,
            |_| None,
        )
        .await;
        assert_eq!(none, None, "a unit no deadline cuts carries none");
    }

    let sooner = at - Duration::from_secs(5);
    let nested = run_unit(
        None,
        spec(ExecutorScope::Request).with_deadline(sooner),
        run_unit(
            None,
            spec(ExecutorScope::Job).with_deadline(at),
            read(),
            |_| true,
            |_| None,
        ),
        |_| true,
        |_| None,
    )
    .await;
    assert_eq!(
        nested,
        Some(sooner),
        "a nested unit ends by its parent's deadline"
    );
}

#[tokio::test]
async fn the_body_runs_on_the_units_executor_under_the_specs_scope() {
    for scope in [ExecutorScope::Request, ExecutorScope::Job] {
        let (binding, _) = Stub::answering(Settlement::Settled);
        let installed = run_unit(
            Some(&binding),
            spec(scope),
            async {
                (
                    current_executor().is_some_and(|executor| {
                        executor
                            .holds()
                            .downcast_ref::<Handle>()
                            .is_some_and(|handle| handle.0 == TransactionPolicy::PerUnit)
                    }),
                    current_executor_scope(),
                )
            },
            |_| true,
            |_| (false, None),
        )
        .await;
        assert_eq!(installed, (true, Some(scope)));
        assert!(
            current_executor().is_none(),
            "the unit's executor ends with it"
        );
    }
}

#[tokio::test]
async fn a_job_install_inside_a_unit_keeps_the_units_scope() {
    for scope in [ExecutorScope::Request, ExecutorScope::Job] {
        let (binding, _) = Stub::answering(Settlement::Settled);
        let reinstalled = run_unit(
            Some(&binding),
            spec(scope),
            async {
                let own = current_executor().expect("the unit's executor");
                with_job_executor(own, async { current_executor_scope() }).await
            },
            |_| true,
            |_| None,
        )
        .await;
        assert_eq!(reinstalled, Some(scope), "a {scope:?} unit");
    }
}

#[tokio::test]
async fn a_job_unit_opened_inside_a_request_runs_under_the_request() {
    let (binding, record) = Stub::answering(Settlement::Settled);
    let job = || {
        run_unit(
            Some(&binding),
            spec(ExecutorScope::Job),
            async { current_executor_scope() },
            |_| true,
            |_| None,
        )
    };
    for (outer, inner) in [
        (ExecutorScope::Request, ExecutorScope::Request),
        (ExecutorScope::Job, ExecutorScope::Job),
    ] {
        let seen = run_unit(Some(&binding), spec(outer), job(), |_| true, |_| None).await;
        assert_eq!(seen, Some(inner), "a job unit inside a {outer:?} unit");
    }
    assert_eq!(
        job().await,
        Some(ExecutorScope::Job),
        "outside every unit, the job's own"
    );
    assert!(
        seen(&record)
            .opened
            .iter()
            .filter(|opened| opened.1 == ExecutorScope::Job)
            .count()
            >= 3,
        "each job unit is opened as the edge declared it",
    );
}

/// `body` as a unit of `binding` under `scope`, undone where it answers `false`.
async fn unit(
    binding: &Arc<dyn UnitOfWork>,
    scope: ExecutorScope,
    body: impl Future<Output = bool> + Send,
) -> bool {
    run_unit(Some(binding), spec(scope), body, |ok| *ok, |_| false).await
}

/// One row, as one caller's rules were asked of it.
pub(crate) fn asked(key: &str) -> AskedRow {
    AskedRow {
        ability: 1,
        entity: std::any::TypeId::of::<()>(),
        key: key.to_owned(),
    }
}

/// The rows the running unit keeps what it learnt of in.
fn learnt() -> ReadableRows {
    readable_rows().expect("a unit runs here")
}

/// A row is judged where its reply is built, which may not be where it was read.
#[tokio::test]
async fn what_a_unit_learns_of_its_rows_is_known_wherever_it_continues_and_to_no_other_unit() {
    let (binding, _) = Stub::answering(Settlement::Settled);
    let known = || async { learnt().refuses(&asked("closed")) };
    let captured = |into| RequestContinuation::capture(into).expect("the unit crosses");
    let request = ExecutorScope::Request;
    assert!(readable_rows().is_none());

    unit(&binding, request, async {
        let handle = || current_executor().expect("the unit's executor");
        assert!(!known().await);
        learnt().keep_asked(asked("closed"), false);
        assert!(with_executor(handle(), known()).await);
        assert!(with_job_executor(handle(), known()).await);
        assert!(unit(&binding, request, known()).await);
        for into in [
            Continuation::Body,
            Continuation::Batch,
            Continuation::Commit,
            Continuation::Task,
        ] {
            assert!(captured(into).scope(known()).await, "{into:?}");
            let again = async { captured(Continuation::Body).scope(known()).await };
            assert!(captured(into).scope(again).await, "{into:?}, then a body");
        }
        true
    })
    .await;
    assert!(!unit(&binding, request, known()).await);

    // A capture runs as the request it is re-entered in, and keeps what its own unit learnt. A
    // task's is lent no executor there: it opens a unit of its own.
    for (scope, into, runs) in [
        (ExecutorScope::Job, Continuation::Body, true),
        (request, Continuation::Task, false),
    ] {
        let mut carried = None;
        unit(&binding, scope, async {
            learnt().keep_asked(asked("closed"), false);
            carried = Some(captured(into));
            true
        })
        .await;
        let carried = carried.expect("a capture");
        if !runs {
            // What a task opens is in no other unit, and so is what its own body opens.
            let opened = || {
                unit(&binding, ExecutorScope::Job, async {
                    current_executor_scope() == Some(ExecutorScope::Job) && known().await
                })
            };
            assert!(carried.scope(opened()).await);
            let body = async { captured(Continuation::Body).scope(opened()).await };
            assert!(carried.scope(body).await);
        }
        let reentered = carried.scope(async {
            assert_eq!(current_executor_scope(), runs.then_some(request));
            assert_eq!(current_executor().is_some(), runs);
            assert_eq!(current_unit_of_work().is_some(), runs);
            known().await
        });
        assert!(unit(&binding, request, reentered).await, "{into:?}");
    }
}

/// The refusals of a unit inside another are both's at once, and its grants once it is kept, but over a
/// refusal of a transaction it runs in, whose writes it does not read.
#[tokio::test]
async fn what_a_unit_inside_learns_is_the_outers_once_it_is_kept() {
    let request = ExecutorScope::Request;
    let policies = [TransactionPolicy::Pool, TransactionPolicy::PerUnit];
    let doubted = Settlement::Unhonoured(UnhonouredError::IN_DOUBT);
    // In doubt, by its own commit or by one its body saw no answer to, it may be kept or not.
    for (answer, unseen, ok, kept) in [
        (Settlement::Settled, false, true, true),
        (Settlement::Settled, false, false, false),
        (doubted, false, true, false),
        (Settlement::Settled, true, false, false),
    ] {
        for around in policies {
            let (outer, _) = Stub::answering(Settlement::Settled);
            let (inner, _) = Stub::answering(answer);
            let body = async {
                learnt().keep_asked(asked("was closed"), false);
                let mut left = None;
                unit(&inner, request, async {
                    learnt().keep_asked(asked("was closed"), true);
                    learnt().keep_asked(asked("closed"), false);
                    assert!(!learnt().refuses(&asked("was closed")));
                    assert!(learnt().refuses(&asked("closed")));
                    left = Some(learnt());
                    if unseen {
                        drop(UnseenCommit::sent());
                    }
                    ok
                })
                .await;
                let ends = around == TransactionPolicy::Pool;
                for (rows, known) in [(learnt(), kept && ends), (left.expect("the inner's"), kept)]
                {
                    assert_eq!(rows.refuses(&asked("was closed")), !known, "in {around:?}");
                    assert!(rows.refuses(&asked("closed")));
                    assert!(!rows.refused_none());
                }
            };
            let spec = UnitSpec::new(spec(request).unit, request, around);
            run_unit(Some(&outer), spec, body, |()| true, |_| ()).await;
        }
    }
}

#[tokio::test]
async fn the_binding_settles_on_the_edges_own_outcome() {
    let (binding, record) = Stub::answering(Settlement::Settled);
    for outcome in [Ok(1u8), Err("the handler failed")] {
        let answered = run_unit(
            Some(&binding),
            spec(ExecutorScope::Request),
            async move { outcome },
            Result::is_ok,
            |_| Err("unhonoured"),
        )
        .await;
        assert_eq!(
            answered, outcome,
            "a settled unit answers what its body did"
        );
    }
    assert_eq!(seen(&record).settled, [true, false]);
    assert_eq!(
        seen(&record).opened,
        [
            (
                "ws.message",
                ExecutorScope::Request,
                TransactionPolicy::PerUnit
            ),
            (
                "ws.message",
                ExecutorScope::Request,
                TransactionPolicy::PerUnit
            ),
        ],
        "one unit per run, opened as the spec declares it",
    );
}

#[tokio::test]
async fn a_success_the_binding_could_not_honour_becomes_the_edges_failure() {
    let why = UnhonouredError::retryable("the unit's transaction could not be committed");
    let (binding, _) = Stub::answering(Settlement::Unhonoured(why));
    let answered = run_unit(
        Some(&binding),
        spec(ExecutorScope::Job),
        async { Ok::<_, UnhonouredError>("the body's own success") },
        Result::is_ok,
        Err,
    )
    .await;
    assert_eq!(answered, Err(why));
}

/// Whatever its rollback met, a failure is what the unit answers, but over a commit its own body
/// left in doubt, which one line says where the driver has not.
#[tokio::test]
async fn a_failure_stands_unless_its_body_left_a_commit_in_doubt() {
    #[derive(Clone, Copy, Debug)]
    enum Leaves {
        /// Every commit answered.
        Nothing,
        /// One nobody waited for, as its caller was cut.
        Unseen,
        /// One whose answer was lost, which its driver said.
        Lost,
    }

    type Ran = Result<(), &'static str>;

    async fn unit(answer: Settlement, body: impl Future<Output = Ran> + Send) -> Ran {
        let (binding, _) = Stub::answering(answer);
        let request = spec(ExecutorScope::Request);
        run_unit(Some(&binding), request, body, Result::is_ok, |why| {
            Err(why.reason)
        })
        .await
    }

    const OWN: &str = "the handler's own failure";
    let run = |answer, leaves, body: Ran| {
        unit(answer, async move {
            match leaves {
                Leaves::Nothing => UnseenCommit::sent().answered(),
                Leaves::Unseen => drop(UnseenCommit::sent()),
                Leaves::Lost => UnseenCommit::sent().lost(),
            }
            tokio::task::yield_now().await;
            body
        })
    };
    let logs = LogCapture::install();
    for answer in [
        Settlement::Settled,
        Settlement::Unhonoured(UnhonouredError::deterministic("rolled back")),
        Settlement::Unhonoured(UnhonouredError::IN_DOUBT),
    ] {
        let ran = run(answer, Leaves::Nothing, Err(OWN)).await;
        assert_eq!(ran, Err(OWN), "{answer:?}");
    }
    for leaves in [Leaves::Lost, Leaves::Unseen] {
        let ran = run(Settlement::Settled, leaves, Ok(())).await;
        assert_eq!(ran, Ok(()), "{leaves:?}: a success is the unit's word");
    }
    let ran = run(Settlement::Settled, Leaves::Lost, Err(OWN)).await;
    assert_eq!(ran, Err(UnhonouredError::IN_DOUBT.reason));
    assert!(logs.events_at(tracing::Level::ERROR).is_empty());
    let ran = run(Settlement::Settled, Leaves::Unseen, Err(OWN)).await;
    assert_eq!(ran, Err(UnhonouredError::IN_DOUBT.reason));
    let line = logs.expect_one(
        ORM,
        "the unit failed over a commit it saw no answer to; its writes may have landed",
    );
    assert_eq!(line.field("outcome").as_deref(), Some("in_doubt"));
    assert_eq!(line.field("transport").as_deref(), Some("ws"));

    // Held by its body still as it answers, as a timer holds the work it gave up on.
    let commit = UnseenCommit::sent();
    let holding = std::future::poll_fn(move |_| {
        let _held = &commit;
        std::task::Poll::Ready(Err(OWN))
    });
    let ran = unit(Settlement::Settled, holding).await;
    assert_eq!(ran, Err(UnhonouredError::IN_DOUBT.reason));
}

/// A binding refusing what the spec asks — a policy it does not support.
struct Refusing;

impl UnitOfWork for Refusing {
    fn open(&self, _: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        Err(UnhonouredError::deterministic(
            "this driver does not support the unit's transaction policy",
        ))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

#[tokio::test]
async fn a_unit_the_binding_refuses_fails_without_running_its_body() {
    let binding: Arc<dyn UnitOfWork> = Arc::new(Refusing);
    let ran = AtomicBool::new(false);
    let answered = run_unit(
        Some(&binding),
        spec(ExecutorScope::Job),
        async {
            ran.store(true, Ordering::SeqCst);
            Ok("the body's own success")
        },
        Result::is_ok,
        Err,
    )
    .await;
    assert_eq!(
        answered,
        Err(UnhonouredError::deterministic(
            "this driver does not support the unit's transaction policy"
        )),
    );
    assert!(!ran.load(Ordering::SeqCst));
}

#[tokio::test]
async fn the_binding_is_ambient_inside_the_body_and_nowhere_else() {
    let (binding, _) = Stub::answering(Settlement::Settled);
    assert!(current_unit_of_work().is_none());
    let inside = run_unit(
        Some(&binding),
        spec(ExecutorScope::Request),
        async { current_unit_of_work() },
        |_| true,
        |_| None,
    )
    .await;
    assert!(inside.is_some_and(|seen| Arc::ptr_eq(&seen, &binding)));
    assert!(current_unit_of_work().is_none());
}

#[tokio::test]
async fn the_body_and_its_executor_are_gone_before_the_unit_settles() {
    let (binding, record) = Stub::answering(Settlement::Settled);
    run_unit(
        Some(&binding),
        spec(ExecutorScope::Request),
        async {
            let held = current_executor().expect("the unit's executor");
            tokio::task::yield_now().await;
            drop(held);
        },
        |()| true,
        |_| (),
    )
    .await;
    assert_eq!(seen(&record).settled, [true]);
}

#[tokio::test]
async fn a_continuation_that_outlives_the_unit_runs_on_a_pool_unit_of_the_same_binding() {
    let (binding, record) = Stub::answering(Settlement::Settled);
    let carried = run_unit(
        Some(&binding),
        spec(ExecutorScope::Request),
        async { RequestContinuation::capture(Continuation::Body) },
        |_| true,
        |_| None,
    )
    .await
    .expect("the unit carries its binding into its body");

    let (policy, scope, bound) = carried
        .scope(async {
            (
                current_executor().and_then(|executor| {
                    executor
                        .holds()
                        .downcast_ref::<Handle>()
                        .map(|handle| handle.0)
                }),
                current_executor_scope(),
                current_unit_of_work().is_some_and(|seen| Arc::ptr_eq(&seen, &binding)),
            )
        })
        .await;
    assert_eq!(policy, Some(TransactionPolicy::Pool));
    assert_eq!(scope, Some(ExecutorScope::Request));
    assert!(bound, "the continuation still answers the binding");
    assert_eq!(
        seen(&record).opened.last(),
        Some(&(
            "ws.message",
            ExecutorScope::Request,
            TransactionPolicy::Pool
        )),
    );
}

#[tokio::test]
async fn a_continuation_that_opens_its_own_unit_carries_no_binding() {
    let (binding, _) = Stub::answering(Settlement::Settled);
    let carried = run_unit(
        Some(&binding),
        spec(ExecutorScope::Request),
        async { RequestContinuation::capture(Continuation::Task) },
        |_| true,
        |_| None,
    )
    .await;
    let crossed = match carried {
        Some(carried) => {
            carried
                .scope(async {
                    (
                        current_executor().is_some(),
                        current_unit_of_work().is_some(),
                    )
                })
                .await
        }
        None => (false, false),
    };
    assert_eq!(crossed, (false, false));
}

#[test]
fn running_a_unit_holds_its_body_once() {
    let heavy = || async {
        let held = [0u8; 32 * 1024];
        tokio::task::yield_now().await;
        std::hint::black_box(&held);
    };
    let alone = std::mem::size_of_val(&heavy());
    let (binding, _) = Stub::answering(Settlement::Settled);
    let size = std::mem::size_of_val(&run_unit(
        Some(&binding),
        spec(ExecutorScope::Request),
        heavy(),
        |()| true,
        |_| (),
    ));
    assert!(
        size < alone + 1024,
        "run_unit weighs {size} bytes around a {alone}-byte unit"
    );
}

/// A binding settling the way a driver owes it: on a task of its own, which
/// answers `answer` after `takes` and then says it ended.
struct Spawning {
    takes: Duration,
    answer: Settlement,
    ended: Arc<AtomicBool>,
}

impl Spawning {
    fn binding(takes: Duration, answer: Settlement) -> (Arc<dyn UnitOfWork>, Arc<AtomicBool>) {
        let ended = Arc::new(AtomicBool::new(false));
        let binding = Self {
            takes,
            answer,
            ended: Arc::clone(&ended),
        };
        (Arc::new(binding), ended)
    }
}

struct SpawningUnit {
    takes: Duration,
    answer: Settlement,
    ended: Arc<AtomicBool>,
}

impl UnitOfWork for Spawning {
    fn open(&self, _: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        Ok(Box::new(SpawningUnit {
            takes: self.takes,
            answer: self.answer,
            ended: Arc::clone(&self.ended),
        }))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

impl OpenUnit for SpawningUnit {
    fn executor(&self) -> Arc<dyn Executor> {
        Arc::new(Handle(TransactionPolicy::PerUnit))
    }

    fn settle(self: Box<Self>, _ok: bool) -> Pin<Box<dyn Future<Output = Settlement> + Send>> {
        let Self {
            takes,
            answer,
            ended,
        } = *self;
        let settling = tokio::spawn(async move {
            tokio::time::sleep(takes).await;
            ended.store(true, Ordering::SeqCst);
            answer
        });
        Box::pin(async move {
            settling
                .await
                .unwrap_or(Settlement::Unhonoured(UnhonouredError::IN_DOUBT))
        })
    }
}

/// A unit whose body answers `outcome` after half a second, cut at one second.
fn racing_its_deadline<T: Send>(
    binding: &Arc<dyn UnitOfWork>,
    outcome: T,
    ok: fn(&T) -> bool,
    unhonoured: fn(UnhonouredError) -> T,
) -> impl Future<Output = T> + Send + use<'_, T> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    run_unit(
        Some(binding),
        spec(ExecutorScope::Request).with_deadline(deadline),
        async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            outcome
        },
        ok,
        unhonoured,
    )
}

#[tokio::test(start_paused = true)]
async fn a_failed_unit_is_answered_at_its_deadline_while_its_rollback_runs_on() {
    let (binding, ended) = Spawning::binding(Duration::from_secs(5), Settlement::Settled);
    let started = tokio::time::Instant::now();
    let answered = racing_its_deadline(&binding, Err::<(), _>("cut"), Result::is_ok, |_| {
        Err("unhonoured")
    })
    .await;
    assert_eq!(answered, Err("cut"));
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(1),
        "answered at its deadline"
    );
    assert!(!ended.load(Ordering::SeqCst), "the rollback still runs");
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        ended.load(Ordering::SeqCst),
        "and ends on the driver's task"
    );
}

#[tokio::test(start_paused = true)]
async fn a_succeeded_unit_waits_for_its_commit_past_its_deadline() {
    let (binding, ended) = Spawning::binding(Duration::from_secs(2), Settlement::Settled);
    let started = tokio::time::Instant::now();
    let answered = racing_its_deadline(&binding, Ok::<_, &str>(7), Result::is_ok, |_| {
        Err("unhonoured")
    })
    .await;
    assert_eq!(answered, Ok(7), "a commit is never cut");
    assert_eq!(started.elapsed(), Duration::from_millis(2500));
    assert!(ended.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn a_unit_dropped_once_its_body_returned_still_completes_its_settle() {
    let (binding, ended) = Spawning::binding(Duration::from_secs(2), Settlement::Settled);
    let dropped = tokio::time::timeout(
        Duration::from_millis(600),
        racing_its_deadline(&binding, Ok::<_, &str>(7), Result::is_ok, |_| {
            Err("unhonoured")
        }),
    )
    .await;
    assert!(dropped.is_err(), "dropped while it settles");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(ended.load(Ordering::SeqCst), "the settle ran to its end");
}

#[tokio::test(start_paused = true)]
async fn a_commit_that_did_not_answer_in_time_fails_the_unit_in_doubt_never_retried() {
    let (binding, _) = Spawning::binding(
        Duration::from_secs(17),
        Settlement::Unhonoured(UnhonouredError::IN_DOUBT),
    );
    let answered =
        racing_its_deadline(&binding, Ok::<_, UnhonouredError>(7), Result::is_ok, Err).await;
    assert_eq!(answered, Err(UnhonouredError::IN_DOUBT));
    const {
        assert!(
            !UnhonouredError::IN_DOUBT.retryable,
            "its writes may have landed"
        )
    };
}

/// A unit no edge deadline bounds, run through `run_unit_bounded` with its body
/// answering `outcome` after `takes`, cut at one second.
fn bounded<T: Send>(
    binding: Option<&Arc<dyn UnitOfWork>>,
    takes: Duration,
    outcome: T,
    cut: T,
    unhonoured: fn(UnhonouredError) -> T,
    ok: fn(&T) -> bool,
) -> impl Future<Output = T> + Send + use<'_, T> {
    nest_rs_database::__private::run_unit_bounded(
        binding,
        spec(ExecutorScope::Job),
        tokio::time::Instant::now() + Duration::from_secs(1),
        async move {
            tokio::time::sleep(takes).await;
            outcome
        },
        ok,
        unhonoured,
        move || cut,
    )
}

#[tokio::test(start_paused = true)]
async fn a_bounded_unit_cuts_its_body_at_its_deadline_as_its_edge_answers() {
    for binding in [
        None,
        Some(Spawning::binding(Duration::ZERO, Settlement::Settled).0),
    ] {
        let started = tokio::time::Instant::now();
        let answered = bounded(
            binding.as_ref(),
            Duration::from_secs(5),
            Ok::<_, &str>(7),
            Err("cut"),
            |_| Err("unhonoured"),
            Result::is_ok,
        )
        .await;
        assert_eq!(answered, Err("cut"), "bound: {}", binding.is_some());
        assert_eq!(started.elapsed(), Duration::from_secs(1));
    }
}

#[tokio::test(start_paused = true)]
async fn a_bounded_unit_still_unsettled_its_net_past_its_deadline_is_in_doubt() {
    let (binding, ended) = Spawning::binding(Duration::from_secs(60), Settlement::Settled);
    let started = tokio::time::Instant::now();
    let answered = bounded(
        Some(&binding),
        Duration::from_millis(500),
        Ok::<_, UnhonouredError>(7),
        Ok(0),
        Err,
        Result::is_ok,
    )
    .await;
    assert_eq!(
        answered,
        Err(UnhonouredError::IN_DOUBT),
        "its commit never answered"
    );
    assert_eq!(
        started.elapsed(),
        Duration::from_secs(17),
        "the deadline, then the binding's settle net"
    );
    assert!(!ended.load(Ordering::SeqCst), "nothing cut the commit");
}

#[tokio::test(start_paused = true)]
async fn a_bounded_unit_settled_within_its_net_answers_its_own_outcome() {
    let (binding, _) = Spawning::binding(Duration::from_secs(10), Settlement::Settled);
    let answered = bounded(
        Some(&binding),
        Duration::from_millis(500),
        Ok::<_, &str>(7),
        Err("cut"),
        |_| Err("unhonoured"),
        Result::is_ok,
    )
    .await;
    assert_eq!(answered, Ok(7), "a commit is never cut");
}

/// The input a stub driver's binding is built from, as a real driver reads its
/// pool and config.
struct StubDriver {
    binding: Arc<dyn UnitOfWork>,
}

/// A driver's binding module, bound through the port's one helper.
struct StubDatabaseModule;

impl Module for StubDatabaseModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        provide_unit_of_work::<(StubDriver,), _, _>(builder, |container| async move {
            container
                .get::<StubDriver>()
                .map(|driver| Arc::clone(&driver.binding))
                .ok_or_else(|| nest_rs_core::anyhow::anyhow!("no stub driver was seeded"))
        })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}

/// A second driver's binding, imported beside the first.
struct OtherDatabaseModule;

impl Module for OtherDatabaseModule {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        provide_unit_of_work::<(StubDriver,), _, _>(builder, |container| async move {
            container
                .get::<StubDriver>()
                .map(|driver| Arc::clone(&driver.binding))
                .ok_or_else(|| nest_rs_core::anyhow::anyhow!("no stub driver was seeded"))
        })
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        builder
    }
}

/// What a hook, or a command, reads of the unit it runs in.
fn in_a_job_unit() -> nest_rs_core::anyhow::Result<()> {
    nest_rs_core::anyhow::ensure!(
        current_executor_scope() == Some(ExecutorScope::Job),
        "it is system work, run under the Job scope"
    );
    nest_rs_core::anyhow::ensure!(
        current_unit_of_work().is_some(),
        "the binding is ambient for what it emits"
    );
    Ok(())
}

#[injectable]
#[derive(Default)]
struct Migrations;

#[hooks]
impl Migrations {
    #[on_module_init]
    async fn verify(&self) -> nest_rs_core::anyhow::Result<()> {
        in_a_job_unit()
    }

    #[on_application_shutdown]
    async fn report(&self) -> nest_rs_core::anyhow::Result<()> {
        in_a_job_unit()
    }
}

#[module(imports = [StubDatabaseModule], providers = [Migrations])]
struct MigrationsModule;

async fn booted<M: Module>(binding: Arc<dyn UnitOfWork>) -> App {
    App::builder()
        .provide(StubDriver { binding })
        .module::<M>()
        .build()
        .await
        .expect("the module boots")
}

#[tokio::test(start_paused = true)]
async fn every_lifecycle_hook_runs_in_a_job_unit_of_the_binding_the_helper_provides() {
    let (binding, record) = Stub::answering(Settlement::Settled);
    let app = booted::<MigrationsModule>(binding).await;
    app.init().await.expect("the init hook ran in its unit");
    let closing = tokio::time::Instant::now();
    app.close().await;

    let seen = seen(&record);
    let hook = (
        nest_rs_core::unit::HOOK.name(),
        ExecutorScope::Job,
        TransactionPolicy::PerUnit,
    );
    assert_eq!(seen.opened, [hook, hook], "one unit per hook");
    assert_eq!(
        seen.settled,
        [true, true],
        "each committed on its hook's Ok"
    );
    assert_eq!(
        seen.deadlines,
        [None, Some(closing + nest_rs_core::SHUTDOWN_HOOKS_TIMEOUT)],
        "an init hook is cut by nothing; a shutdown hook by the hooks' one budget",
    );
}

#[injectable]
#[derive(Default)]
struct RefusingSeed;

#[hooks]
impl RefusingSeed {
    #[on_module_init]
    async fn seed(&self) -> nest_rs_core::anyhow::Result<()> {
        Err(nest_rs_core::anyhow::anyhow!(
            "the seed found a duplicate key"
        ))
    }
}

#[module(imports = [StubDatabaseModule], providers = [RefusingSeed])]
struct RefusingSeedModule;

#[tokio::test]
async fn a_hook_answering_err_rolls_its_unit_back_and_fails_the_boot() {
    let (binding, record) = Stub::answering(Settlement::Settled);
    let app = booted::<RefusingSeedModule>(binding).await;
    let refused = app
        .init()
        .await
        .expect_err("the hook's error fails the boot");
    assert!(
        format!("{refused:#}").contains("duplicate key"),
        "{refused:#}"
    );
    assert_eq!(seen(&record).settled, [false], "rolled back");
}

#[injectable]
#[derive(Default)]
struct Warmer;

#[hooks]
impl Warmer {
    #[on_module_init]
    async fn warm(&self) {}
}

#[module(imports = [StubDatabaseModule], providers = [Warmer])]
struct WarmerModule;

#[tokio::test]
async fn a_commit_the_binding_could_not_honour_fails_the_boot_saying_why() {
    let why = UnhonouredError::retryable("the unit's transaction could not be committed");
    let (binding, record) = Stub::answering(Settlement::Unhonoured(why));
    let app = booted::<WarmerModule>(binding).await;
    let refused = app
        .init()
        .await
        .expect_err("a hook whose writes did not land did not succeed");
    assert!(
        refused
            .chain()
            .any(|cause| cause.downcast_ref::<UnhonouredError>() == Some(&why)),
        "{refused:#}"
    );
    assert_eq!(seen(&record).settled, [true]);
}

#[tokio::test]
async fn a_command_runs_in_a_job_unit_of_the_binding_on_the_policy_it_says() {
    let (binding, record) = Stub::answering(Settlement::Settled);
    let app = booted::<StubDatabaseModule>(binding).await;
    let whole = app.system_unit(async || in_a_job_unit());
    whole.await.expect("it ran in its unit");
    let on_the_pool = app.system_unit(async || in_a_job_unit());
    let on_the_pool = on_the_pool.transactional(false).await;
    on_the_pool.expect("it ran in its unit");

    let seen = seen(&record);
    let unit = |policy| {
        let name = nest_rs_core::unit::SYSTEM_UNIT.name();
        (name, ExecutorScope::Job, policy)
    };
    let policies = [TransactionPolicy::PerUnit, TransactionPolicy::Pool];
    assert_eq!(seen.opened, policies.map(unit));
    assert_eq!(seen.settled, [true, true]);
    assert_eq!(seen.deadlines, [None, None], "nothing cuts it");
}

#[tokio::test]
async fn a_command_whose_commit_nobody_answered_is_told_so() {
    let logs = nest_rs_testing::LogCapture::install();
    let (binding, record) = Stub::answering(Settlement::Unhonoured(UnhonouredError::IN_DOUBT));
    let app = booted::<StubDatabaseModule>(binding).await;
    let told = app.system_unit(async || in_a_job_unit()).await;

    let told = told.expect_err("its writes may not have landed");
    assert_eq!(told.downcast_ref(), Some(&UnhonouredError::IN_DOUBT));
    assert_eq!(seen(&record).settled, [true]);
    let line = logs.expect_one(
        nest_rs_core::operation_log::TARGET,
        nest_rs_core::unit::SYSTEM_UNIT.name(),
    );
    assert_eq!(line.field("outcome").as_deref(), Some("error"));
}

#[tokio::test]
async fn two_bindings_through_the_helper_fail_the_boot_in_the_ports_words() {
    let (binding, _) = Stub::answering(Settlement::Settled);
    let Err(refused) = App::builder()
        .provide(StubDriver { binding })
        .module::<StubDatabaseModule>()
        .module::<OtherDatabaseModule>()
        .build()
        .await
    else {
        panic!("one binding would run every unit, the other none");
    };
    let contested = refused
        .downcast_ref::<ContestedDeclarationError>()
        .unwrap_or_else(|| panic!("not the contest: {refused:#}"));
    assert_eq!(contested.remedy, BACKEND_REMEDY);
}

#[expect(
    dead_code,
    reason = "the binding is declared for the container to resolve, never read"
)]
#[injectable]
struct InjectsTheBinding {
    #[inject]
    units: Arc<dyn UnitOfWork>,
}

#[module(providers = [InjectsTheBinding])]
struct NoBindingModule;

/// `AppUnitsModule` below lists the port in this binary, a module this app does
/// not reach, so the access graph says it: the port's line all the same. With
/// no module listing it, `tests/unlisted` holds the unmet dependency's.
#[tokio::test]
async fn a_provider_injecting_the_port_with_no_binding_is_refused_naming_the_first_party_one() {
    let Err(refused) = App::builder().module::<NoBindingModule>().build().await else {
        panic!("nothing binds the port");
    };
    let violation = refused
        .downcast::<nest_rs_core::AccessGraphError>()
        .unwrap_or_else(|refused| panic!("not an access violation: {refused:#}"));
    assert_eq!(violation.remedy.as_deref(), Some(BACKEND_REMEDY));
    assert!(
        BACKEND_REMEDY.contains("`nest_rs::seaorm::SeaOrmDatabaseModule`"),
        "{BACKEND_REMEDY}"
    );
}

/// A unit of work the app binds itself, in a module of its own.
#[injectable]
#[derive(Default)]
struct AppUnits;

impl UnitOfWork for AppUnits {
    fn open(&self, _: &UnitSpec) -> Result<Box<dyn OpenUnit>, UnhonouredError> {
        Err(UnhonouredError::deterministic(
            "the app's units open nothing here",
        ))
    }

    fn settle_net(&self) -> Duration {
        Duration::from_secs(16)
    }
}

#[module(providers = [AppUnits as dyn UnitOfWork])]
struct AppUnitsModule;

#[module(imports = [AppUnitsModule, NoBindingModule])]
struct UnitsListedBesideTheirReader;

/// The module listing the port is the fix, whatever the port names: a driver's
/// binding imported beside it would register the key twice.
#[tokio::test]
async fn a_reader_beside_the_module_listing_the_port_is_told_that_module() {
    let Err(refused) = App::builder()
        .module::<UnitsListedBesideTheirReader>()
        .build()
        .await
    else {
        panic!("the reader imports nothing");
    };
    let violation = refused
        .downcast::<nest_rs_core::AccessGraphError>()
        .unwrap_or_else(|refused| panic!("not an access violation: {refused:#}"));
    assert_eq!(
        (violation.consumer, violation.owner),
        ("InjectsTheBinding", "AppUnitsModule")
    );
    let said = violation.to_string();
    assert!(said.contains("— add `AppUnitsModule` to"), "{said}");
    assert!(!said.contains(BACKEND_REMEDY), "{said}");
}

#[module(imports = [AppUnitsModule], providers = [InjectsTheBinding])]
struct ReaderOverItsUnits;

#[tokio::test]
async fn following_that_sentence_boots_on_the_apps_units() {
    let app = App::builder()
        .module::<ReaderOverItsUnits>()
        .build()
        .await
        .unwrap_or_else(|refused| panic!("the import is the fix: {refused:#}"));
    assert!(app.container().get::<InjectsTheBinding>().is_some());
    assert!(app.container().get::<AppUnits>().is_some());
}
