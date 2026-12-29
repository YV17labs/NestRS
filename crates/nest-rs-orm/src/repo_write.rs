//! [`RepoWrite`] — one write of the unit of work running here.

use std::pin::Pin;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Criteria, EngineError, Entity, EntityInfo, Lease, Reference, RowFilter, RowReader, Statement,
    UnitTurn, Value,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;

/// One write of the unit of work running here. Refused, failed or cut before it answers, it leaves
/// its unit able only to roll back, or a caller going on would commit the rest without it. Where it
/// found no row alone, there was nothing to undo and its unit goes on.
pub(crate) struct RepoWrite {
    turn: UnitTurn,
}

impl RepoWrite {
    /// Its turn, taken before its caller's rules are read: what they refuse ends it too.
    pub(crate) async fn begin() -> Result<Self, RepoError> {
        let turn = UnitTurn::to_write().await?;
        Ok(Self { turn })
    }

    /// What `work` does on the unit's connection, in a transaction of its own on a pool.
    pub(crate) async fn run<T>(
        mut self,
        work: impl AsyncFnOnce(&mut Lease) -> Result<T, RepoError>,
    ) -> Result<T, RepoError> {
        let done = self.turn.lease().await?.in_transaction(work).await;
        self.ended(done)
    }

    /// `done`, which is its end.
    pub(crate) fn ended<T>(self, done: Result<T, RepoError>) -> Result<T, RepoError> {
        if matches!(done, Ok(_) | Err(RepoError::NotFound)) {
            self.turn.keep();
        }
        done
    }
}

/// What a write answers that finds no row of `entity` by the key `asked` for: that none is there,
/// whichever it is. One that stands out of its caller's reach is said to the operator alone, which
/// takes a read that no other write pays for.
pub(crate) async fn unfound(
    lease: &mut Lease,
    scope: RepoScope,
    entity: &'static EntityInfo,
    asked: Criteria,
) -> RepoError {
    let every = match scope {
        RepoScope::Everyone => return RepoError::NotFound,
        // It reaches the deleted ones too.
        RepoScope::Caller(Action::Delete) => RowFilter::unscoped().with_deleted(),
        RepoScope::Caller(_) => RowFilter::unscoped(),
    };
    let stands = Statement::exists(entity, every, asked);
    let id = named(stands.values());
    match lease.answered(stands, |row| row.read::<bool>()).await {
        Ok(stands) if stands.contains(&true) => scope.unreached(entity, id),
        Ok(_) => {}
        Err(met) => return met.into(),
    }
    RepoError::NotFound
}

/// A statement on its way. Boxed: an async closure within the one [`RepoWrite::run`] takes is not
/// known to be `Send`.
pub(crate) type Sending<'l, T> =
    Pin<Box<dyn Future<Output = Result<Option<T>, EngineError>> + Send + 'l>>;

/// What `send` makes of `write`, a statement writing `entity`. Where it wrote no row, one of the keys
/// it gives may be at fault, which is said. Where none is by then, one may have come back since the
/// write, and the statement `again` builds is sent in its place, once.
pub(crate) async fn written<T>(
    lease: &mut Lease,
    scope: RepoScope,
    entity: &'static EntityInfo,
    mut write: Statement,
    again: impl FnOnce() -> Result<Option<Statement>, RepoError>,
    send: impl for<'l> Fn(&'l mut Lease, Statement) -> Sending<'l, T>,
) -> Result<Option<T>, RepoError> {
    let mut again = Some(again);
    loop {
        let asked = write.take_references();
        let written = send(lease, write).await?;
        if written.is_some() || asked.is_empty() {
            return Ok(written);
        }
        unknown(lease, scope, entity, asked).await?;
        write = match again.take().map(|again| again()).transpose()?.flatten() {
            Some(write) => write,
            None => return Ok(None),
        };
    }
}

/// Why a write of `entity` that wrote no row did not, where one of `asked`, the keys it gives, points
/// to no row it may. A read of their own tells, which a write that wrote never pays for.
pub(crate) async fn unknown(
    lease: &mut Lease,
    scope: RepoScope,
    entity: &'static EntityInfo,
    asked: Vec<Reference>,
) -> Result<(), RepoError> {
    if asked.is_empty() {
        return Ok(());
    }
    let read = Statement::referenced(entity, &asked);
    let stand = |row: &mut RowReader<'_>| {
        let each = asked.iter().map(|_| Ok((row.read()?, row.read()?)));
        each.collect::<Result<Vec<(bool, bool)>, EngineError>>()
    };
    let stand = lease.answered(read, stand).await?.pop().unwrap_or_default();
    let missing = asked.into_iter().zip(stand);
    let missing = missing.filter_map(|(key, (reached, live))| (!reached).then_some((key, live)));
    match missing.collect::<Vec<_>>() {
        missing if missing.is_empty() => Ok(()),
        missing => Err(match scope {
            RepoScope::Everyone => missing[0].0.missing().into(),
            RepoScope::Caller(_) => scope.unknown(entity, &missing),
        }),
    }
}

/// `key` as a line names a row by it: a `Uuid` and a number do, and anything else is the row's own
/// words, which no line says.
fn named(key: &[Value]) -> Option<String> {
    let part = |value: &Value| match value {
        Value::Uuid(id) => Some(id.to_string()),
        Value::SmallInt(id) => Some(id.to_string()),
        Value::Int(id) => Some(id.to_string()),
        Value::BigInt(id) => Some(id.to_string()),
        _ => None,
    };
    let parts: Option<Vec<String>> = key.iter().map(part).collect();
    parts.map(|parts| parts.join(","))
}

/// The row a write answers, and whether its caller may leave it so.
pub(crate) fn judged<E: Entity>(row: &mut RowReader<'_>) -> Result<(E, bool), EngineError> {
    Ok((E::read(row)?, row.is_kept()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_names_a_row_by_its_id_and_never_by_its_words() {
        assert_eq!(named(&[Value::BigInt(7)]).as_deref(), Some("7"));
        let nil = named(&[Value::Uuid(Default::default())]);
        assert_eq!(nil.as_deref(), Some("00000000-0000-0000-0000-000000000000"));
        let pair = [Value::BigInt(7), Value::Int(3)];
        assert_eq!(named(&pair).as_deref(), Some("7,3"));
        let words = || Value::Text("ada@example.com".into());
        for key in [vec![words()], vec![Value::BigInt(7), words()]] {
            assert_eq!(named(&key), None);
        }
    }
}
