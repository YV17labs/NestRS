//! [`RepoLock`] — the rows of a select, held until the transaction ends.

use std::marker::PhantomData;

use nest_rs_database::__private::{Entity, IfHeld, RowLock, Statement};

use crate::error::RepoError;
use crate::repo_select::RepoSelect;

/// The rows of a select, held until the transaction ends, as [`RepoSelect::for_update`] says. `W` is
/// [`Unwaiting`] once it says what becomes of a row another transaction holds.
#[must_use = "nothing is read, nor held, until it runs"]
pub struct RepoLock<E, R = E, W = Waiting> {
    rows: RepoSelect<E, R>,
    of: PhantomData<fn() -> W>,
}

/// A row another transaction holds is waited for.
pub struct Waiting;

/// No row is waited for.
pub struct Unwaiting;

impl<E: Entity, R: Send + 'static> RepoLock<E, R> {
    pub(crate) fn new(mut rows: RepoSelect<E, R>, lock: RowLock) -> Self {
        rows.rows.asked.lock(lock);
        Self {
            rows,
            of: PhantomData,
        }
    }

    /// The rows no other transaction holds, the ones one does being left out, and not counted by a
    /// `limit`: how several workers take the next row of a table without meeting.
    pub fn skip_locked(self) -> RepoLock<E, R, Unwaiting> {
        self.if_held(IfHeld::Skip)
    }

    /// None of the rows where another transaction holds one, which is
    /// [`Locked`](RepoError::Locked): nothing is waited for.
    pub fn no_wait(self) -> RepoLock<E, R, Unwaiting> {
        self.if_held(IfHeld::Refuse)
    }

    fn if_held(mut self, if_held: IfHeld) -> RepoLock<E, R, Unwaiting> {
        self.rows.rows.asked.if_held(if_held);
        RepoLock {
            rows: self.rows,
            of: PhantomData,
        }
    }
}

impl<E: Entity, R: Send + 'static, W> RepoLock<E, R, W> {
    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Statement, RepoError> {
        self.rows.statement()
    }

    /// Every row, each held.
    pub fn all(self) -> impl Future<Output = Result<Vec<R>, RepoError>> + Send {
        self.rows.all()
    }

    /// The first row, held alone.
    pub fn one(self) -> impl Future<Output = Result<Option<R>, RepoError>> + Send {
        self.rows.one()
    }

    /// The row whose key is `id`, held, where it is one of them.
    pub fn find_by_id(
        self,
        id: E::Key,
    ) -> impl Future<Output = Result<Option<R>, RepoError>> + Send {
        self.rows.find_by_id(id)
    }
}
