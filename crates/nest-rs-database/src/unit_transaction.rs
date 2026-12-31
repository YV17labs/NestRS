//! [`UnitTransaction`] — the transaction a unit of work runs in, or an atomic block's level of
//! one.

use std::mem;
use std::pin::pin;
use std::sync::{Arc, Mutex as Registry, PoisonError};

use futures_util::future::BoxFuture;
use nest_rs_core::{
    Continuation, RequestContinuation, TaskContext, contained_panic, error_message, panic,
};
use tokio::sync::{Mutex, OwnedMappedMutexGuard, OwnedMutexGuard, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

use crate::__private::with_executor;
use crate::atomic::AtomicBlock;
use crate::engine_error::{EngineError, ErrorClass};
use crate::error::{AtomicError, UnhonouredError};
use crate::executor::{Deferred, Executor, HeldTransaction, Holds};
use crate::lease::{Lease, unanswered};
use crate::outbox::Outbox;
use crate::target::ORM;
use crate::unit_pool::UnitPool;
use crate::unseen_commit::UnseenCommit;

/// A transaction its first statement opens: a unit's own, or the level of one an atomic block
/// rolls back alone.
pub(crate) struct UnitTransaction {
    around: Around,
    /// The edge its lines name.
    transport: &'static str,
    /// Its turn: a statement holds it while it runs, and a block nested in it from its first
    /// statement until it settles, since a statement sent beside one would undo with it.
    stands: Arc<Mutex<Stands>>,
    /// When its turn was last taken.
    taken: Registry<Instant>,
    /// `None` once it settles, and nothing more starts on it.
    after_commit: Registry<Option<Vec<Deferred>>>,
}

/// What a transaction is opened on.
pub(crate) enum Around {
    Pool(UnitPool),
    Transaction(Arc<UnitTransaction>),
}

/// Where a transaction stands.
pub(crate) enum Stands {
    /// Nothing was sent. `undone` where it can only roll back all the same, and then whether the
    /// same thing asked again may be answered.
    Unbegun {
        undone: Option<bool>,
    },
    Begun(Begun),
}

/// A transaction the server holds open, until it ends.
pub(crate) struct Begun {
    on: On,
    transport: &'static str,
    ended: bool,
}

enum On {
    /// The connection its transaction is open on.
    Lease(Box<Lease>),
    /// The one around it, whose turn this keeps.
    Level(OwnedMappedMutexGuard<Stands, Begun>),
}

/// How a transaction ended.
pub(crate) enum Ended {
    /// As what ran in it did, `kept` where that succeeded.
    Settled { kept: bool },
    /// What ran in it succeeded, over something that cannot stand.
    Poisoned { clears: bool },
    /// A handle on it outlived what ran in it.
    Escaped,
    /// The server refused to settle it, and keeps nothing of it.
    Refused(EngineError),
    /// Nothing says whether what it wrote was kept.
    InDoubt(EngineError),
}

impl UnitTransaction {
    pub(crate) fn new(around: Around, transport: &'static str) -> Self {
        Self {
            around,
            transport,
            stands: Arc::new(Mutex::new(Stands::Unbegun { undone: None })),
            taken: Registry::new(Instant::now()),
            after_commit: Registry::new(Some(Vec::new())),
        }
    }

    pub(crate) fn transport(&self) -> &'static str {
        self.transport
    }

    /// Its turn, after those who asked before: refused once one of them keeps it for longer than a
    /// statement may take, since that one may be kept by the very caller that asks.
    pub(crate) async fn turn(&self) -> Result<OwnedMutexGuard<Stands>, EngineError> {
        let wait = self.pool().pool().statement_wait();
        let mut turn = pin!(Arc::clone(&self.stands).lock_owned());
        let mut until = Instant::now() + wait;
        loop {
            if let Ok(turn) = timeout_at(until, turn.as_mut()).await {
                *self.taken() = Instant::now();
                return Ok(turn);
            }
            until = *self.taken() + wait;
            if until <= Instant::now() {
                return Err(EngineError::met(ErrorClass::NoTurn, NO_TURN));
            }
        }
    }

    /// Never held across an await.
    fn taken(&self) -> std::sync::MutexGuard<'_, Instant> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The connection its statements run on, the transaction opened by the first.
    pub(crate) async fn begun<'s>(
        &self,
        stands: &'s mut Stands,
    ) -> Result<&'s mut Lease, EngineError> {
        if self.held().is_none() {
            return Err(outlived());
        }
        if let Stands::Unbegun { undone } = stands {
            // Refused that turn, it sent nothing, and stands as it did.
            let around = match &self.around {
                Around::Pool(_) => None,
                Around::Transaction(around) => Some((around, around.turn().await?)),
            };
            match self.begin(around).await {
                Ok(mut begun) => {
                    if let Some(clears) = *undone {
                        begun.lease().condemn(clears);
                    }
                    *stands = Stands::Begun(begun);
                }
                // One around it was refused its turn: nothing was sent, and each stands as it did.
                Err(met) if met.class() == ErrorClass::NoTurn => return Err(met),
                Err(met) => {
                    stands.condemn(repeats(met.class()));
                    return Err(met);
                }
            }
        }
        match stands {
            Stands::Begun(begun) => Ok(begun.lease()),
            Stands::Unbegun { .. } => Err(outlived()),
        }
    }

    /// Open it, in the turn of what is `around` it: one given up on before the server answered
    /// leaves that as it was.
    async fn begin(
        &self,
        around: Option<(&Arc<Self>, OwnedMutexGuard<Stands>)>,
    ) -> Result<Begun, EngineError> {
        let mut on = match around {
            None => On::Lease(Box::new(self.pool().lease().await?)),
            Some((around, mut stands)) => {
                Box::pin(around.begun(&mut stands)).await?;
                let level = OwnedMutexGuard::try_map(stands, |stands| match stands {
                    Stands::Begun(begun) => Some(begun),
                    Stands::Unbegun { .. } => None,
                });
                On::Level(level.map_err(|_held| outlived())?)
            }
        };
        on.lease().open().await?;
        Ok(Begun {
            on,
            transport: self.transport,
            ended: false,
        })
    }

    /// Whether it holds nothing: neither a transaction, nor work waiting for its commit, nor a
    /// failure to answer for.
    pub(crate) fn is_untouched(&self) -> bool {
        let stands = self.stands.try_lock();
        stands.is_ok_and(|stands| matches!(*stands, Stands::Unbegun { undone: None }))
            && self.held().as_ref().is_none_or(Vec::is_empty)
    }

    /// Keep `work` until this ends, under what its unit carries into its commit.
    fn hold(&self, work: Deferred) {
        let on_pool = with_executor(Arc::new(self.pool().clone()), work);
        self.adopt(vec![
            match RequestContinuation::capture(Continuation::Commit) {
                Some(carried) => Box::pin(carried.scope(on_pool)),
                None => Box::pin(on_pool),
            },
        ]);
    }

    fn adopt(&self, work: Vec<Deferred>) {
        let refused = match self.held().as_mut() {
            Some(held) => {
                held.extend(work);
                0
            }
            None => work.len(),
        };
        if refused > 0 {
            tracing::warn!(
                target: ORM,
                transport = self.transport,
                outcome = "discarded",
                "after-commit work registered on a boundary that has already settled; it will \
                 not run",
            );
        }
    }

    pub(crate) fn pool(&self) -> &UnitPool {
        match &self.around {
            Around::Pool(pool) => pool,
            Around::Transaction(around) => around.pool(),
        }
    }

    /// Never held across an await.
    fn held(&self) -> std::sync::MutexGuard<'_, Option<Vec<Deferred>>> {
        let held = self.after_commit.lock();
        held.unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether its commit would leave something to run again.
    fn leaves(&self) -> bool {
        let held = self.held().as_ref().is_some_and(|held| !held.is_empty());
        match self.stands.try_lock().as_deref_mut() {
            Ok(Stands::Begun(begun)) => begun.lease().leaves(held),
            _ => held,
        }
    }

    /// Settle it on a task no caller cuts, which then runs what it held: how it ended, said at once
    /// where a handle on it `escaped`, and that task, where it leaves its caller something to wait
    /// for.
    pub(crate) fn settling(
        self: Arc<Self>,
        ok: bool,
        escaped: bool,
    ) -> (
        impl Future<Output = Ended> + Send + 'static,
        Option<JoinHandle<()>>,
    ) {
        let settles = self.pool().pool().settles().clone();
        let leaves = ok && !escaped && self.leaves();
        let commit = leaves.then(UnseenCommit::sent);
        let (answer, answered) = oneshot::channel();
        // What names the unit crosses with it: a line filed on a bare task would not.
        let settling = TaskContext::capture(Continuation::Commit).carry(async move {
            let transport = self.transport;
            let settled = panic::contain(async move {
                let (ended, held) = self.settle(ok, escaped).await;
                // Its caller may have stopped listening, and the settle goes on.
                let _unheard = answer.send(ended);
                held.run().await;
            });
            if let Err(payload) = settled.await {
                contained_panic!(
                    target: ORM,
                    payload.as_ref(),
                    "a transaction's settle panicked",
                    transport,
                );
            }
        });
        let task = settles.spawn(settling);
        let ended = async move {
            if escaped {
                return Ended::Escaped;
            }
            let ended = answered.await.unwrap_or_else(|_gone| match ok {
                true => Ended::InDoubt(EngineError::unanswered()),
                false => Ended::Settled { kept: false },
            });
            if let Some(commit) = commit {
                match ended {
                    Ended::InDoubt(_) => commit.lost(),
                    _ => commit.answered(),
                }
            }
            ended
        };
        (ended, leaves.then_some(task))
    }

    /// End it, what it wrote kept where `ok`, nothing condemned it and no handle on it outlived
    /// what ran in it, as `escaped` says; and hand on the work that waited for that.
    async fn settle(&self, ok: bool, escaped: bool) -> (Ended, Held) {
        // Nothing starts on it from here on, and what an escaped handle has in flight ends first.
        let mut held = Held {
            transport: self.transport,
            work: self.held().take().unwrap_or_default(),
            kept: false,
        };
        let stands = self.turn().await.map(|mut turn| {
            let nothing = Stands::Unbegun { undone: None };
            mem::replace(&mut *turn, nothing)
        });
        let begun = !matches!(stands, Ok(Stands::Unbegun { .. }));
        let ended = match stands {
            Ok(Stands::Begun(begun)) => begun.end(ok && !escaped).await,
            Ok(Stands::Unbegun {
                undone: Some(clears),
            }) if ok => Ended::Poisoned { clears },
            Ok(Stands::Unbegun { .. }) => Ended::Settled { kept: ok },
            // Kept without being awaited, it is undone once let go of.
            Err(_) => Ended::Escaped,
        };
        let ended = if escaped { Ended::Escaped } else { ended };
        self.say(&ended, ok, begun);
        held.kept = ended.kept();
        (ended, held)
    }

    /// What no caller is told, or a caller alone would be.
    fn say(&self, ended: &Ended, ok: bool, opened: bool) {
        let transport = self.transport;
        let outcome = match ok {
            true => "rollback_and_fail",
            false => "rollback",
        };
        match (ended, &self.around) {
            (Ended::Escaped, Around::Pool(_)) => tracing::error!(
                target: ORM,
                transport,
                opened,
                outcome,
                "executor escaped into a spawned task",
            ),
            (Ended::Escaped, Around::Transaction(_)) => tracing::error!(
                target: ORM,
                transport,
                opened,
                outcome,
                "atomic block's executor escaped into a task that outlived it",
            ),
            (Ended::Poisoned { clears }, Around::Pool(_)) if opened => tracing::error!(
                target: ORM,
                transport,
                outcome,
                retryable = clears,
                "a statement inside this transaction failed, was refused or was dropped, but the \
                 boundary reported success; nothing it wrote could be committed",
            ),
            (Ended::Poisoned { clears }, Around::Pool(_)) => tracing::error!(
                target: ORM,
                transport,
                outcome = "fail",
                retryable = clears,
                "a statement failed before this boundary could open its transaction, but the \
                 boundary reported success; nothing it meant to write was written",
            ),
            (Ended::Refused(met), Around::Pool(_)) if met.class() == ErrorClass::Conflict => {
                let error = error_message(met);
                tracing::warn!(target: ORM, transport, %error, "serialization conflict at commit");
            }
            (Ended::Refused(met), Around::Pool(_)) => tracing::error!(
                target: ORM,
                transport,
                error = %error_message(met),
                retryable = met.class().may_clear(),
                "transaction commit failed",
            ),
            (Ended::InDoubt(met), _) => unanswered(transport, met),
            _ => {}
        }
    }
}

impl Drop for UnitTransaction {
    fn drop(&mut self) {
        let held = self.held().as_ref().map_or(0, Vec::len);
        discarded(self.transport, held);
    }
}

impl Stands {
    /// Leave it able only to roll back; `clears` says whether the same thing asked again may be
    /// answered. What condemned it first stands.
    pub(crate) fn condemn(&mut self, clears: bool) {
        match self {
            Self::Unbegun { undone } => {
                undone.get_or_insert(clears);
            }
            Self::Begun(begun) => begun.lease().condemn(clears),
        }
    }

    /// How many rows it inserted, changed or erased.
    pub(crate) fn written(&mut self) -> u64 {
        match self {
            Self::Unbegun { .. } => 0,
            Self::Begun(begun) => begun.lease().rows(),
        }
    }

    /// What it met of another transaction, where something was sent.
    pub(crate) fn conflict(&mut self) -> Option<EngineError> {
        match self {
            Self::Unbegun { .. } => None,
            Self::Begun(begun) => begun.lease().conflict(),
        }
    }
}

impl Ended {
    /// Whether what ran in it succeeded, and stands.
    pub(crate) fn kept(&self) -> bool {
        matches!(self, Self::Settled { kept: true })
    }
}

impl On {
    fn lease(&mut self) -> &mut Lease {
        match self {
            Self::Lease(lease) => lease,
            Self::Level(around) => around.lease(),
        }
    }
}

impl Begun {
    fn lease(&mut self) -> &mut Lease {
        self.on.lease()
    }

    /// End it, what it wrote kept where `ok` and nothing condemned it.
    async fn end(mut self, ok: bool) -> Ended {
        let undone = self.lease().undone().await;
        let keep = ok && undone.is_none();
        let answered = self.lease().end(keep).await;
        self.ended = true;
        if let Err(met) = answered {
            let transport = self.transport;
            match &mut self.on {
                On::Lease(lease) if keep => {
                    return match lease.in_doubt() {
                        true => Ended::InDoubt(met),
                        false => Ended::Refused(met),
                    };
                }
                // Its connection closes with its lease, and the server undoes it there.
                On::Lease(_) => tracing::warn!(
                    target: ORM,
                    transport,
                    outcome = "rollback",
                    error = %error_message(&met),
                    "transaction rolled back by closing its connection; nothing it wrote stands",
                ),
                On::Level(around) => {
                    around.lease().leave(met.class().may_clear());
                    around.unsettled(transport, &met);
                    return Ended::Refused(met);
                }
            }
        }
        match undone {
            Some(clears) if ok => Ended::Poisoned { clears },
            _ => Ended::Settled { kept: keep },
        }
    }

    /// The server did not settle the block nested in this, with `met`.
    fn unsettled(&self, transport: &'static str, met: &EngineError) {
        let error = error_message(met);
        match &self.on {
            On::Lease(_) => tracing::error!(
                target: ORM,
                transport,
                %error,
                outcome = "rollback_and_fail",
                "an atomic block's savepoint could not be settled; its unit cannot commit",
            ),
            On::Level(_) => tracing::error!(
                target: ORM,
                transport,
                %error,
                outcome = "rollback_and_fail",
                "an atomic block's savepoint could not be settled; the block it is nested in can \
                 only roll back",
            ),
        }
    }
}

impl Drop for Begun {
    /// Dropped before it ended, nothing vouches for what it wrote: its connection closes, or
    /// what is around it can only roll back.
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        let transport = self.transport;
        match &mut self.on {
            On::Lease(_) => tracing::warn!(
                target: ORM,
                transport,
                outcome = "abandoned",
                "transaction abandoned without settling; its locks are held until the abandoned \
                 statement drains",
            ),
            On::Level(around) => {
                around.lease().leave(false);
                match around.on {
                    On::Lease(_) => tracing::warn!(
                        target: ORM,
                        transport,
                        outcome = "abandoned",
                        "atomic block abandoned before it settled; its unit cannot commit",
                    ),
                    On::Level(_) => tracing::debug!(
                        target: ORM,
                        transport,
                        outcome = "abandoned",
                        "atomic block abandoned before it settled; the block it is nested in can \
                         only roll back",
                    ),
                }
            }
        }
    }
}

/// The work a transaction held for its commit: dropped with it where nothing was kept, as where its
/// settle is cut.
pub(crate) struct Held {
    transport: &'static str,
    work: Vec<Deferred>,
    kept: bool,
}

impl Held {
    /// Run it where the transaction was kept.
    pub(crate) async fn run(mut self) {
        if !self.kept {
            return;
        }
        for work in mem::take(&mut self.work) {
            if let Err(payload) = panic::contain(work).await {
                contained_panic!(
                    target: ORM,
                    payload.as_ref(),
                    "after-commit work panicked; the transaction had already committed",
                    transport = self.transport,
                );
            }
        }
    }

    /// Hand it to `around` where the block was kept.
    fn hand_to(mut self, around: &UnitTransaction) {
        if self.kept {
            around.adopt(mem::take(&mut self.work));
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        discarded(self.transport, self.work.len());
    }
}

fn discarded(transport: &'static str, discarded: usize) {
    if discarded > 0 {
        tracing::debug!(
            target: ORM,
            transport,
            discarded,
            "after-commit work discarded: the boundary committed nothing",
        );
    }
}

/// Whether what `class` undid may stand on another run: a pool closing under this one leaves
/// the next process its own.
fn repeats(class: ErrorClass) -> bool {
    class.may_clear() || class == ErrorClass::Closed
}

const NO_TURN: &str = "its unit of work runs one statement at a time, and its turn did not come: \
                       another one, or an atomic block of the unit, runs for too long, or is kept \
                       without being awaited";

fn outlived() -> EngineError {
    EngineError::met(
        ErrorClass::NoUnit,
        "the unit of work this executor belongs to has settled; nothing more runs on it",
    )
}

/// The handle a unit, or an atomic block, installs on its transaction.
pub(crate) struct Installed(Arc<UnitTransaction>);

impl Installed {
    pub(crate) fn new(transaction: UnitTransaction) -> Self {
        Self(Arc::new(transaction))
    }

    pub(crate) fn transaction(&self) -> &Arc<UnitTransaction> {
        &self.0
    }

    /// The transaction, and whether a handle on it is still held beside this one.
    pub(crate) fn taken(self: Arc<Self>) -> (Arc<UnitTransaction>, bool) {
        let escaped = Arc::strong_count(&self) > 1 || Arc::strong_count(&self.0) > 1;
        (Arc::clone(&self.0), escaped)
    }
}

impl Executor for Installed {
    fn holds(&self) -> Holds<'_> {
        Holds::Transaction(self)
    }
}

impl HeldTransaction for Installed {
    fn after_commit(&self, work: Deferred) {
        self.0.hold(work);
    }

    fn savepoint(&self) -> Arc<dyn AtomicBlock> {
        let around = Around::Transaction(Arc::clone(&self.0));
        Arc::new(Self::new(UnitTransaction::new(around, self.0.transport)))
    }

    /// None until this pool keeps one: a push is filed at once, its unit committing or not.
    fn outbox(&self) -> Option<&dyn Outbox> {
        None
    }
}

impl AtomicBlock for Installed {
    fn settle(self: Arc<Self>, ok: bool) -> BoxFuture<'static, Result<(), AtomicError>> {
        let (transaction, escaped) = self.taken();
        Box::pin(async move {
            let ended = match &transaction.around {
                Around::Transaction(around) => {
                    let (ended, held) = transaction.settle(ok, escaped).await;
                    held.hand_to(around);
                    ended
                }
                Around::Pool(pool) => pool.settle(&transaction, ok, escaped).await,
            };
            match ended {
                Ended::Settled { .. } => Ok(()),
                Ended::Escaped => Err(AtomicError::Escaped),
                Ended::Poisoned { clears } => Err(AtomicError::Poisoned { retryable: clears }),
                Ended::Refused(met) => Err(AtomicError::Database(Box::new(met))),
                Ended::InDoubt(_) => {
                    Err(AtomicError::Database(Box::new(UnhonouredError::IN_DOUBT)))
                }
            }
        })
    }
}
