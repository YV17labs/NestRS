//! [`retry_on_conflict`] — work run again where it met another transaction.

use std::error::Error;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use nest_rs_core::{Backoff, Retries, error_message, process_seed};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{EngineError, ErrorClass, UnitTurn};
use nest_rs_database::{AtomicError, atomic};

/// How many times it runs, the first included.
const ATTEMPTS: u32 = 3;

/// The wait after the first, and after the second.
const WAITS: Backoff = Backoff::new(Duration::from_millis(5), Duration::from_millis(10));

/// How many calls this process made, so that two of them never wait alike.
static CALLS: AtomicU64 = AtomicU64::new(0);

/// Why an attempt did not stand.
enum Attempt<E> {
    Work(E),
    Block(AtomicError),
}

impl<E> From<AtomicError> for Attempt<E> {
    fn from(met: AtomicError) -> Self {
        Self::Block(met)
    }
}

/// What `work` answers, run in an [`atomic`](fn@atomic) of its own, and again where it met another
/// transaction: a deadlock, a serialization failure, or a row that came or went between two statements
/// of one write. It runs three times at most, 5 then 10 milliseconds apart, each within a fifth.
///
/// Its connection says what it met, so an app's own error is run again as [`RepoError`] is, though it
/// hides its cause, and so is an `Ok` whose block could not be kept. A conflict that `work` went on past
/// in an `atomic` is forgotten once it sends another statement. Any other `Err` is answered at once.
///
/// An attempt that does not stand leaves nothing: neither its writes, nor its locks, nor the events it
/// held for the commit; what the unit wrote before it stands. What it did elsewhere, a mail sent or a
/// call made, is done again: so no edge runs a unit again, and `work` holds what may be. The last
/// attempt answers its own error, and each conflict is a line at `warn`.
///
/// Around a unit without a transaction, `work` has one of its own, whose `COMMIT` alone says what became
/// of it: it is run again where it met a conflict, and never where nothing answered, since it may have
/// landed. Inside a transaction, what was locked before `work` stays locked: take in it the locks it may
/// meet another over. One of these inside another multiplies the attempts, three times three.
///
/// ```
/// use nest_rs_orm::__private::{Repo, RepoError, retry_on_conflict};
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Account {
///     id: i64,
///     balance: i64,
/// }
///
/// # async fn pay(from: i64, to: i64, amount: i64) -> Result<(), RepoError> {
/// let account = |id| Repo::<Account>::unscoped().update(id);
/// retry_on_conflict(|| async move {
///     account(from).set(Account::balance, Account::balance - amount).await?;
///     account(to).set(Account::balance, Account::balance + amount).await?;
///     Ok::<_, RepoError>(())
/// })
/// .await
/// # }
/// ```
///
/// [`RepoError`]: crate::error::RepoError
pub async fn retry_on_conflict<T, E, W>(work: impl FnMut() -> W + Send) -> Result<T, E>
where
    T: Send,
    E: From<AtomicError> + Send,
    W: Future<Output = Result<T, E>> + Send,
{
    Box::pin(attempts(work)).await
}

async fn attempts<T, E, W>(mut work: impl FnMut() -> W + Send) -> Result<T, E>
where
    T: Send,
    E: From<AtomicError> + Send,
    W: Future<Output = Result<T, E>> + Send,
{
    let seed = process_seed() ^ CALLS.fetch_add(1, Ordering::Relaxed);
    let (mut waits, mut attempt) = (Retries::new(WAITS, seed), 1);
    loop {
        let mut conflict = None;
        let tried = atomic(async {
            let done = work().await;
            // Before the block settles: its connection may be another's by then.
            conflict = UnitTurn::conflict().await;
            done.map_err(Attempt::Work)
        });
        let failed = match tried.await {
            Ok(done) => return Ok(done),
            Err(Attempt::Work(failed)) => failed,
            Err(Attempt::Block(failed)) => {
                // What a `COMMIT` answered says alone what became of it.
                if let AtomicError::Database(met) = &failed {
                    conflict = conflict_of(met.as_ref());
                }
                failed.into()
            }
        };
        let Some(met) = conflict else {
            return Err(failed);
        };
        let error = error_message(&met);
        if attempt == ATTEMPTS {
            tracing::warn!(
                target: ORM,
                attempt,
                attempts = ATTEMPTS,
                %error,
                "transaction conflict — retry budget exhausted",
            );
            return Err(failed);
        }
        tracing::warn!(
            target: ORM,
            attempt,
            attempts = ATTEMPTS,
            %error,
            "transaction conflict — retrying",
        );
        attempt += 1;
        tokio::time::sleep(waits.next_wait()).await;
    }
}

/// The conflict `met` is, where it is one.
fn conflict_of(met: &(dyn Error + 'static)) -> Option<EngineError> {
    let met = met.downcast_ref::<EngineError>()?;
    (met.class() == ErrorClass::Conflict).then(|| met.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_five_milliseconds_then_ten_each_within_a_fifth() {
        for seed in 0..1000 {
            let mut waits = Retries::new(WAITS, seed);
            for around in [5, 10] {
                let around = Duration::from_millis(around);
                let wait = waits.next_wait();
                assert!(wait.abs_diff(around) <= around / 5, "{seed}: {wait:?}");
            }
        }
    }
}
