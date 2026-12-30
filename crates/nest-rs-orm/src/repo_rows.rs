//! [`RepoRows`] — which rows a select asks for, and whose.

use nest_rs_authz::Action;
use nest_rs_database::__private::{Criteria, EntityInfo, RowFilter};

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
}
