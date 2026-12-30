//! [`ReadAs`] — what a row a statement answers is read as.

use std::sync::Arc;

use crate::engine_error::EngineError;
use crate::row_reader::RowReader;
use crate::row_with::RowWith;

type Read<R> = dyn Fn(&mut RowReader<'_>) -> Result<R, EngineError> + Send + Sync;

/// How a row is read as an `R`: a row of an entity, and what was added to it.
pub struct ReadAs<R>(Reads<R>);

enum Reads<R> {
    /// By a function alone, as an entity reads its own.
    Plain(fn(&mut RowReader<'_>) -> Result<R, EngineError>),
    Built(Arc<Read<R>>),
}

impl<R> Clone for ReadAs<R> {
    fn clone(&self) -> Self {
        Self(match &self.0 {
            Reads::Plain(read) => Reads::Plain(*read),
            Reads::Built(read) => Reads::Built(Arc::clone(read)),
        })
    }
}

impl<R> ReadAs<R> {
    /// As `read` does.
    pub const fn new(read: fn(&mut RowReader<'_>) -> Result<R, EngineError>) -> Self {
        Self(Reads::Plain(read))
    }

    /// As `read` does, which holds how it reads what a row is made of.
    pub(crate) fn built(
        read: impl Fn(&mut RowReader<'_>) -> Result<R, EngineError> + Send + Sync + 'static,
    ) -> Self {
        Self(Reads::Built(Arc::new(read)))
    }

    /// The next `R` of `row`.
    pub fn read(&self, row: &mut RowReader<'_>) -> Result<R, EngineError> {
        match &self.0 {
            Reads::Plain(read) => read(row),
            Reads::Built(read) => read(row),
        }
    }

    /// The same, and `next` after it, one member longer.
    pub(crate) fn then<N: 'static>(self, next: ReadAs<N>) -> ReadAs<R::Row>
    where
        R: RowWith<N> + 'static,
    {
        ReadAs::built(move |row| {
            let first = self.read(row)?;
            Ok(first.with(next.read(row)?))
        })
    }
}
