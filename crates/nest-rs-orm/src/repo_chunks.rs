//! [`RepoChunks`] — the rows of a select, read some at a time in the order of their key.

use std::mem;

use nest_rs_database::__private::{Entity, RowReader, Statement, Value};

use crate::error::RepoError;
use crate::repo_rows::{RepoRows, Told};
use crate::repo_select::RepoSelect;

/// The rows of a select, some at a time, as [`RepoSelect::chunks`] says.
#[must_use = "nothing is read until `next` is asked"]
pub struct RepoChunks<E, R = E> {
    rows: RepoSelect<E, R>,
    size: u64,
    /// How many are left to read at most, where something says it.
    left: Option<u64>,
    /// The key of the last one read.
    last: Option<Vec<Value>>,
}

impl<E: Entity, R: Send + 'static> RepoChunks<E, R> {
    pub(crate) fn new(rows: RepoSelect<E, R>, size: u64) -> Self {
        Self {
            size,
            left: rows.rows.asked.most(),
            last: None,
            rows,
        }
    }

    /// The next rows, and none once every one was read. Refused, or dropped before it answers, it is
    /// asked again for the same ones.
    pub async fn next(&mut self) -> Result<Option<Vec<R>>, RepoError> {
        Box::pin(self.read()).await
    }

    /// The statement `next` sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(&self) -> Result<Statement, RepoError> {
        Ok(self.piece(self.wanted())?.statement(Told::Rows)?.0)
    }

    /// How many rows `next` asks for.
    fn wanted(&self) -> u64 {
        self.left.map_or(self.size, |left| left.min(self.size))
    }

    /// The `wanted` rows after the last one read.
    fn piece(&self, wanted: u64) -> Result<RepoRows, RepoError> {
        if self.size == 0 {
            return Err(RepoError::other("a chunk holds a row at least"));
        }
        let mut rows = self.rows.rows.clone();
        rows.asked.by_key(rows.entity).map_err(RepoError::other)?;
        if let Some(last) = &self.last {
            rows.asked.after(rows.entity, last.clone());
        }
        rows.asked.at_most(wanted);
        Ok(rows)
    }

    async fn read(&mut self) -> Result<Option<Vec<R>>, RepoError> {
        let wanted = self.wanted();
        let piece = self.piece(wanted)?;
        if wanted == 0 {
            return Ok(None);
        }
        let mut last = Vec::new();
        let read = |row: &mut RowReader<'_>| {
            last.clear();
            last.extend(row.key().cloned());
            self.rows.read.read(row)
        };
        let rows = piece.all(Told::Rows, read).await?;
        let full = u64::try_from(rows.len()).is_ok_and(|read| read == wanted);
        self.left = match full {
            true => self.left.map(|left| left - wanted),
            false => Some(0),
        };
        if rows.is_empty() {
            return Ok(None);
        }
        self.last = Some(mem::take(&mut last));
        Ok(Some(rows))
    }
}
