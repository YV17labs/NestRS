//! [`RepoRows`] — which rows a select asks for, and whose.

use std::sync::Arc;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    AskedColumns, Criteria, EngineError, EntityInfo, OfCaller, RowReader, Statement, Subquery,
    UnitTurn,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;

/// The rows a select asks for, whatever it answers of them.
#[derive(Clone)]
pub(crate) struct RepoRows {
    pub(crate) entity: &'static EntityInfo,
    pub(crate) asked: Criteria,
    /// Whether those a soft delete stamped are among them.
    pub(crate) deleted: bool,
    scope: RepoScope,
}

/// What is answered of them.
#[derive(Clone)]
pub(crate) enum Told {
    /// Each.
    Rows,
    /// What these ask of them, group by group or all together.
    Groups(Criteria),
    /// Whether there is one.
    Any,
}

impl RepoRows {
    pub(crate) fn new(entity: &'static EntityInfo, scope: RepoScope) -> Self {
        Self {
            entity,
            asked: Criteria::default(),
            // A delete erases a row a soft delete stamped too.
            deleted: matches!(scope, RepoScope::Caller(Action::Delete)),
            scope,
        }
    }

    /// The statement answering `told` of those it reaches in the unit running here, and whether it
    /// may reach one, whatever the table holds.
    pub(crate) fn statement(self, told: Told) -> Result<(Statement, bool), RepoError> {
        let Self { entity, asked, .. } = self;
        let groups = match &told {
            Told::Groups(groups) => Some(groups),
            Told::Rows | Told::Any => None,
        };
        let filter = self
            .scope
            .filter(entity, [&asked].into_iter().chain(groups))?;
        let filter = match self.deleted {
            true => filter.with_deleted(),
            false => filter,
        };
        let reaches = !filter.is_never();
        let statement = match told {
            Told::Rows => Statement::rows(entity, filter, asked),
            Told::Groups(groups) => Statement::groups(entity, filter, asked, groups),
            Told::Any => Statement::exists(entity, filter, asked),
        };
        Ok((statement, reaches))
    }

    /// The select of them, or of what `groups` asks of them, that another statement writes inside
    /// itself, its rows held there to the same caller.
    pub(crate) fn subquery(self, groups: Option<Box<Criteria>>) -> Subquery {
        let scope = self.scope;
        let caller = matches!(scope, RepoScope::Caller(_)).then(|| -> Arc<OfCaller> {
            Arc::new(move |entity, asked: &AskedColumns| scope.reaching(entity, asked).ok())
        });
        Subquery::new(self.entity, self.asked, groups, self.deleted, caller)
    }

    /// Every row that statement answers, each as `read` reads it.
    pub(crate) async fn all<R>(
        self,
        told: Told,
        read: impl FnMut(&mut RowReader<'_>) -> Result<R, EngineError>,
    ) -> Result<Vec<R>, RepoError> {
        let mut turn = self.turn().await?;
        let (statement, true) = self.statement(told)? else {
            return Ok(Vec::new());
        };
        let lease = turn.lease().await?;
        Ok(lease.answered(statement, read).await?)
    }

    /// The turn its statement takes.
    pub(crate) async fn turn(&self) -> Result<UnitTurn, RepoError> {
        if !self.asked.locks() {
            return Ok(UnitTurn::to_read().await?);
        }
        self.asked.lockable().map_err(RepoError::other)?;
        Ok(UnitTurn::to_lock().await?)
    }
}
