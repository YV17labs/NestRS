use std::any::Any;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use crate::block::{OpenBlock, undoable};
use crate::error::AtomicError;
use crate::executor::{Executor, atomic_block, with_executor};

/// Run `work` atomically: inside a savepoint of the ambient transaction, or in
/// a transaction of its own when the ambient executor holds none. `Ok` keeps
/// its writes and hands its after-commit work to the enclosing unit; `Err`, a
/// panic, or a statement that failed inside rolls the block back alone and
/// drops its after-commit work. Nothing is sent to the database until the
/// block's first statement, so a block that never queries costs no round trip.
///
/// ```
/// use nest_rs_database::{AtomicError, atomic};
///
/// #[derive(Debug)]
/// enum SignUpError {
///     Atomic(AtomicError),
/// }
///
/// impl From<AtomicError> for SignUpError {
///     fn from(err: AtomicError) -> Self {
///         Self::Atomic(err)
///     }
/// }
///
/// # #[nest_rs_core::main]
/// # async fn main() {
/// let outcome = atomic(async { Ok::<_, SignUpError>("written") }).await;
/// assert!(matches!(
///     outcome,
///     Err(SignUpError::Atomic(AtomicError::Unsupported)),
/// ));
/// # }
/// ```
///
/// The block reads the ambient executor where it is first polled, runs `work`
/// with the block installed in its place under the same scope, and leaves the
/// ability untouched. Outside any unit of work it answers
/// [`AtomicError::Unsupported`] without polling `work`.
///
/// A unit of work the framework opened waits for an open block: its own
/// statements queue until the block settles, since a statement issued beside
/// the block would land inside its savepoint and roll back with it. A
/// statement issued from inside a block on an enclosing unit's executor would
/// wait for itself, so the driver refuses it. A long block holds its unit for
/// its whole length.
///
/// A block dropped before it settles — cancelled by a timeout or a `select!` —
/// rolls back. Once its savepoint was answered, which its first statement
/// sends, what it sits in keeps nothing either: a unit of work it sits in
/// directly can no longer commit, so nothing that unit wrote stands; a block
/// it is nested in can only roll back — an `Ok` kept over it answers
/// [`AtomicError::Poisoned`] — and the unit around that block commits what it
/// wrote beside it. Dropped sooner, it leaves what it sits in as it was. A block
/// of its own on a pool unit dropped while it commits leaves the `COMMIT` to
/// finish on its driver's task, and a unit whose body then fails is in doubt
/// ([`UnhonouredError::IN_DOUBT`](crate::UnhonouredError::IN_DOUBT)), as is the
/// attempt of a resilience policy it ran in. Over the framework's own ORM, a
/// block that only read and held no work leaves no doubt. Once that `COMMIT` is
/// answered the block waits for the work it held as long as its caller has time,
/// then answers it ([`wait_for_held_work`](crate::wait_for_held_work)).
pub fn atomic<'a, T, E, F>(work: F) -> impl Future<Output = Result<T, E>> + Send + 'a
where
    F: Future<Output = Result<T, E>> + Send + 'a,
    T: Send + 'a,
    E: From<AtomicError> + Send + 'a,
{
    // Not an `async fn`: its state would keep `work` beside the future built
    // from it, and nested blocks would weigh twice their size at every level.
    Atomic::Unopened(work)
}

/// The executor installed for an atomic block's duration, settled once by
/// [`atomic`](fn@atomic).
///
/// A driver returns one from [`HeldPool::transaction`](crate::HeldPool::transaction)
/// and from [`HeldTransaction::savepoint`](crate::HeldTransaction::savepoint):
/// its statements run inside the block, which
/// [holds](Executor::holds) that transaction, and the work
/// [`after_commit`](crate::after_commit) hands it is held until the block
/// settles.
pub trait AtomicBlock: Executor {
    /// Keep the block's writes and hand its held after-commit work to the
    /// enclosing unit when `ok`, or roll them back and drop that work. Called
    /// once, after the block's work ended, whatever way it ended.
    fn settle(
        self: Arc<Self>,
        ok: bool,
    ) -> Pin<Box<dyn Future<Output = Result<(), AtomicError>> + Send>>;
}

/// What [`atomic`](fn@atomic) returns.
enum Atomic<'a, F, T, E> {
    /// Not polled yet: the block is opened where it first runs.
    Unopened(F),
    /// The work runs with the block installed. `work` is declared first so a
    /// cancelled block drops it, with every handle it took on the block, before
    /// the block itself.
    Running {
        work: Pin<Box<dyn Future<Output = Worked<T, E>> + Send + 'a>>,
        block: Arc<dyn AtomicBlock>,
    },
    /// The work ended; the block settles before its result is handed back.
    Settling {
        settle: Pin<Box<dyn Future<Output = Result<(), AtomicError>> + Send>>,
        ended: Ended<T, E>,
    },
    Done,
}

// `work` is never pinned in place: it moves into a box of its own on the first
// poll, so the future stays movable whatever `work` is.
impl<F, T, E> Unpin for Atomic<'_, F, T, E> {}

/// What the work returned, and what it ran in, undone unless it is settled as kept.
type Worked<T, E> = (Result<T, E>, OpenBlock);

/// How the block's work ended.
enum Ended<T, E> {
    Returned(Worked<T, E>),
    Panicked(Box<dyn Any + Send>),
}

impl<'a, F, T, E> Future for Atomic<'a, F, T, E>
where
    F: Future<Output = Result<T, E>> + Send + 'a,
    T: Send + 'a,
    E: From<AtomicError> + Send + 'a,
{
    type Output = Result<T, E>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        loop {
            match std::mem::replace(this, Atomic::Done) {
                Atomic::Unopened(work) => {
                    let Some(block) = atomic_block() else {
                        return Poll::Ready(Err(AtomicError::Unsupported.into()));
                    };
                    let installed: Arc<dyn Executor> = block.clone();
                    *this = Atomic::Running {
                        work: Box::pin(undoable(OpenBlock::here, with_executor(installed, work))),
                        block,
                    };
                }
                Atomic::Running { mut work, block } => {
                    // Caught to settle the block, then resumed as it was: a
                    // unit around this one still contains and reports it.
                    let ended = match catch_unwind(AssertUnwindSafe(|| work.as_mut().poll(cx))) {
                        Ok(Poll::Pending) => {
                            *this = Atomic::Running { work, block };
                            return Poll::Pending;
                        }
                        Ok(Poll::Ready(worked)) => Ended::Returned(worked),
                        Err(payload) => Ended::Panicked(payload),
                    };
                    drop(work);
                    let ok = matches!(ended, Ended::Returned((Ok(_), _)));
                    *this = Atomic::Settling {
                        settle: block.settle(ok),
                        ended,
                    };
                }
                Atomic::Settling { mut settle, ended } => {
                    let Poll::Ready(settled) = settle.as_mut().poll(cx) else {
                        *this = Atomic::Settling { settle, ended };
                        return Poll::Pending;
                    };
                    return match ended {
                        Ended::Panicked(payload) => resume_unwind(payload),
                        Ended::Returned((result, opened)) => {
                            opened.settle(settled.is_ok() && result.is_ok());
                            Poll::Ready(settled.map_err(E::from).and(result))
                        }
                    };
                }
                Atomic::Done => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::executor::{current_executor, with_job_executor, with_request_executor};
    use crate::readable_rows::{AskedRow, readable_rows};
    use crate::{
        Deferred, ExecutorScope, HeldPool, HeldTransaction, Holds, Outbox, OutboxKept,
        current_executor_scope,
    };

    #[derive(Debug)]
    enum Failure {
        Atomic(AtomicError),
        Work,
    }

    impl From<AtomicError> for Failure {
        fn from(err: AtomicError) -> Self {
            Self::Atomic(err)
        }
    }

    /// What a block was asked to do, in order.
    #[derive(Default)]
    struct Settlements(Mutex<Vec<bool>>);

    impl Settlements {
        fn seen(&self) -> Vec<bool> {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
    }

    /// A unit in a transaction, whose savepoint answers `answer` when settled.
    struct Unit {
        settlements: Arc<Settlements>,
        answer: fn() -> Result<(), AtomicError>,
    }

    impl Unit {
        fn new(answer: fn() -> Result<(), AtomicError>) -> (Arc<Self>, Arc<Settlements>) {
            let settlements = Arc::new(Settlements::default());
            let unit = Arc::new(Self {
                settlements: Arc::clone(&settlements),
                answer,
            });
            (unit, settlements)
        }
    }

    impl Executor for Unit {
        fn holds(&self) -> Holds<'_> {
            Holds::Transaction(self)
        }
    }

    impl HeldTransaction for Unit {
        fn after_commit(&self, _work: Deferred) {
            unreachable!("no test holds work on this unit")
        }

        fn savepoint(&self) -> Arc<dyn AtomicBlock> {
            Arc::new(Block {
                opened_as: "savepoint",
                settlements: Arc::clone(&self.settlements),
                answer: self.answer,
            })
        }

        fn outbox(&self) -> Option<&dyn Outbox> {
            None
        }
    }

    /// The same unit on the pool, whose block is a transaction of its own.
    struct PoolUnit(Arc<Unit>);

    impl Executor for PoolUnit {
        fn holds(&self) -> Holds<'_> {
            Holds::Pool(self)
        }
    }

    impl HeldPool for PoolUnit {
        fn transaction(&self) -> Arc<dyn AtomicBlock> {
            Arc::new(Block {
                opened_as: "transaction",
                settlements: Arc::clone(&self.0.settlements),
                answer: self.0.answer,
            })
        }

        fn outbox(&self) -> Option<&dyn OutboxKept> {
            None
        }
    }

    struct Block {
        /// Which of its driver's two blocks this is.
        opened_as: &'static str,
        settlements: Arc<Settlements>,
        answer: fn() -> Result<(), AtomicError>,
    }

    impl Executor for Block {
        fn holds(&self) -> Holds<'_> {
            Holds::Transaction(self)
        }
    }

    impl HeldTransaction for Block {
        fn after_commit(&self, _work: Deferred) {
            unreachable!("no test holds work on this block")
        }

        fn savepoint(&self) -> Arc<dyn AtomicBlock> {
            unreachable!("no test nests a block in this one")
        }

        fn outbox(&self) -> Option<&dyn Outbox> {
            None
        }
    }

    /// The block the ambient executor is, as its driver opened it.
    fn on_block() -> Option<&'static str> {
        let ambient = current_executor()?;
        ambient
            .holds()
            .downcast_ref::<Block>()
            .map(|block| block.opened_as)
    }

    impl AtomicBlock for Block {
        fn settle(
            self: Arc<Self>,
            ok: bool,
        ) -> Pin<Box<dyn Future<Output = Result<(), AtomicError>> + Send>> {
            self.settlements
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(ok);
            let answer = (self.answer)();
            Box::pin(async move { answer })
        }
    }

    fn settles() -> Result<(), AtomicError> {
        Ok(())
    }

    fn refuses() -> Result<(), AtomicError> {
        Err(AtomicError::Database("RELEASE refused".into()))
    }

    #[tokio::test]
    async fn outside_any_unit_the_work_never_runs() {
        let ran = AtomicBool::new(false);
        let outcome = atomic(async {
            ran.store(true, Ordering::SeqCst);
            Ok::<_, Failure>(())
        })
        .await;

        assert!(matches!(
            outcome,
            Err(Failure::Atomic(AtomicError::Unsupported))
        ));
        assert!(!ran.load(Ordering::SeqCst), "the work is never polled");
    }

    #[tokio::test]
    async fn the_block_is_a_savepoint_in_a_transaction_and_a_transaction_of_its_own_on_the_pool() {
        let (unit, _) = Unit::new(settles);
        let in_transaction =
            with_request_executor(unit.clone(), atomic(async { Ok::<_, Failure>(on_block()) }));
        assert!(
            matches!(in_transaction.await, Ok(Some("savepoint"))),
            "a handle holding a transaction opens a savepoint of it"
        );

        let on_pool = with_request_executor(
            Arc::new(PoolUnit(unit)),
            atomic(async { Ok::<_, Failure>(on_block()) }),
        );
        assert!(
            matches!(on_pool.await, Ok(Some("transaction"))),
            "a handle holding the pool opens a transaction of its own"
        );
    }

    #[tokio::test]
    async fn the_block_is_read_where_it_first_runs() {
        let (unit, settlements) = Unit::new(settles);
        let block = atomic(async { Ok::<_, Failure>(()) });

        let outcome = with_request_executor(unit, block).await;

        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(settlements.seen(), [true]);
    }

    #[tokio::test]
    async fn the_work_runs_on_the_block_under_the_units_scope() {
        let (unit, _) = Unit::new(settles);
        let seen = with_job_executor(
            unit,
            atomic(async { Ok::<_, Failure>((on_block().is_some(), current_executor_scope())) }),
        )
        .await;

        assert!(
            matches!(seen, Ok((true, Some(ExecutorScope::Job)))),
            "{seen:?}"
        );
    }

    #[tokio::test]
    async fn the_unit_gets_its_executor_back_once_the_block_settled() {
        let (unit, _) = Unit::new(settles);
        with_request_executor(unit, async {
            let settled = atomic(async { Ok::<_, Failure>(()) }).await;
            assert!(settled.is_ok(), "{settled:?}");
            assert!(current_executor().is_some_and(|e| e.holds().downcast_ref::<Unit>().is_some()));
        })
        .await;
    }

    #[tokio::test]
    async fn an_ok_keeps_the_block_and_returns_the_value() {
        let (unit, settlements) = Unit::new(settles);
        let outcome = with_request_executor(unit, atomic(async { Ok::<_, Failure>(7) })).await;

        assert!(matches!(outcome, Ok(7)));
        assert_eq!(settlements.seen(), [true]);
    }

    #[tokio::test]
    async fn an_err_rolls_the_block_back_and_returns_the_error() {
        let (unit, settlements) = Unit::new(settles);
        let outcome =
            with_request_executor(unit, atomic(async { Err::<(), _>(Failure::Work) })).await;

        assert!(matches!(outcome, Err(Failure::Work)));
        assert_eq!(settlements.seen(), [false]);
    }

    #[tokio::test]
    async fn a_block_that_cannot_settle_answers_why_over_the_works_value() {
        let (unit, settlements) = Unit::new(refuses);
        let outcome = with_request_executor(unit, atomic(async { Ok::<_, Failure>(()) })).await;

        assert!(
            matches!(outcome, Err(Failure::Atomic(AtomicError::Database(_)))),
            "{outcome:?}"
        );
        assert_eq!(settlements.seen(), [true]);
    }

    /// A refusal is known at once, however the block ends, and a grant no one else's until it is kept.
    #[tokio::test]
    async fn a_refusal_heard_in_a_block_is_known_at_once_and_a_grant_once_it_is_kept() {
        let asked = |key: &str| AskedRow {
            ability: 1,
            entity: TypeId::of::<()>(),
            key: key.to_owned(),
        };
        let learnt = || readable_rows().expect("a unit runs here");
        for (answer, result, kept) in [
            (settles as fn() -> _, Ok(()), true),
            (settles, Err(Failure::Work), false),
            (refuses, Ok(()), false),
        ] {
            let (unit, _) = Unit::new(answer);
            with_request_executor(unit, async {
                let unit = learnt();
                unit.keep_asked(asked("opened"), false);
                let block = atomic(async {
                    learnt().keep_asked(asked("opened"), true);
                    learnt().keep_asked(asked("closed"), false);
                    assert!(!learnt().refuses(&asked("opened")));
                    assert!(unit.refuses(&asked("opened")));
                    assert!(learnt().refuses(&asked("closed")));
                    assert!(unit.refuses(&asked("closed")));
                    // Read beside the block, as the row stood before it.
                    unit.keep_asked(asked("closed"), true);
                    assert!(learnt().refuses(&asked("closed")));
                    result
                });
                assert_eq!(block.await.is_ok(), kept);
                assert_eq!(unit.refuses(&asked("opened")), !kept);
                assert!(unit.refuses(&asked("closed")));
            })
            .await;
        }
    }

    #[tokio::test]
    async fn a_panic_rolls_the_block_back_and_unwinds_on() {
        let (unit, settlements) = Unit::new(settles);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let unwound =
            nest_rs_core::panic::contain(with_request_executor(unit, atomic(explode()))).await;
        std::panic::set_hook(previous);

        let payload = unwound.expect_err("the panic unwinds past the block");
        assert_eq!(
            nest_rs_core::panic::panic_message(payload.as_ref()),
            "inside the block"
        );
        assert_eq!(settlements.seen(), [false]);
    }

    async fn explode() -> Result<(), Failure> {
        panic!("inside the block")
    }

    #[test]
    fn a_block_holds_the_unit_it_runs_once() {
        let heavy = || async {
            let held = [0u8; 32 * 1024];
            tokio::task::yield_now().await;
            std::hint::black_box(&held);
            Ok::<_, Failure>(())
        };
        let alone = std::mem::size_of_val(&heavy());
        let size = std::mem::size_of_val(&atomic(heavy()));
        assert!(
            size < alone + 1024,
            "atomic weighs {size} bytes around a {alone}-byte unit",
        );
    }
}
