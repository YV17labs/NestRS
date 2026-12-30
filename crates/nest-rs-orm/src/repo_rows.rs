//! [`RepoRows`] — which rows a select asks for, and whose.

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Criteria, EngineError, EntityInfo, RowFilter, RowReader, Statement, UnitTurn,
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

    /// Those it reaches in the unit running here, of which it asks what it was told to, and what
    /// `groups` does of them all.
    pub(crate) fn filtered(&self, groups: Option<&Criteria>) -> Result<RowFilter, RepoError> {
        let asked = [&self.asked].into_iter().chain(groups);
        let filter = self.scope.filter(self.entity, asked)?;
        Ok(match self.deleted {
            true => filter.with_deleted(),
            false => filter,
        })
    }

    /// The statement answering them, or what `groups` asks of them.
    pub(crate) fn statement(self, groups: Option<Criteria>) -> Result<Statement, RepoError> {
        let filter = self.filtered(groups.as_ref())?;
        Ok(self.stated(filter, groups))
    }

    /// The same: none where no row answers it whatever the table holds.
    pub(crate) fn answerable(
        self,
        groups: Option<Criteria>,
    ) -> Result<Option<Statement>, RepoError> {
        let filter = self.filtered(groups.as_ref())?;
        Ok((!filter.is_never()).then(|| self.stated(filter, groups)))
    }

    fn stated(self, filter: RowFilter, groups: Option<Criteria>) -> Statement {
        match groups {
            Some(groups) => Statement::groups(self.entity, filter, self.asked, groups),
            None => Statement::rows(self.entity, filter, self.asked),
        }
    }

    /// Every row that statement answers, each as `read` reads it.
    pub(crate) async fn all<R>(
        self,
        groups: Option<Criteria>,
        read: impl FnMut(&mut RowReader<'_>) -> Result<R, EngineError>,
    ) -> Result<Vec<R>, RepoError> {
        let mut turn = self.turn().await?;
        let Some(statement) = self.answerable(groups)? else {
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
