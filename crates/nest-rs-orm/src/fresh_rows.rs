//! [`FreshRows`] — what fills the rows an insert gives.

use nest_rs_database::__private::{
    Changeset, ColumnName, Entity, EntityInfo, RowFilter, Timestamp, Value,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;

/// What fills the rows an insert gives: one instant, what the caller's grants hold each to, and,
/// worked out once for all that say the same columns, what they may leave.
pub(crate) struct FreshRows {
    scope: RepoScope,
    entity: &'static EntityInfo,
    now: Timestamp,
    pinned: Vec<(ColumnName, Value)>,
    pub(crate) alike: Vec<Alike>,
}

/// What the rows that say the same columns share.
pub(crate) struct Alike {
    /// Each column they are given, and whether their caller said it.
    outline: Vec<(ColumnName, bool)>,
    /// Those their caller chose.
    pub(crate) chosen: Vec<ColumnName>,
    pub(crate) allowed: RowFilter,
}

const UNSAID: &str = "what its caller is granted fills it, and an insert of \
                      `Repo::<Post>::unscoped()` has none: say it with `.set`";

impl FreshRows {
    pub(crate) fn of(scope: RepoScope, entity: &'static EntityInfo) -> Self {
        Self {
            scope,
            entity,
            now: Timestamp::now(),
            pinned: scope.pinned(entity),
            alike: Vec::new(),
        }
    }

    /// What the caller may leave of the rows that say what `given` does, by its place in `alike`.
    fn allowed(&mut self, given: &Changeset) -> Result<usize, RepoError> {
        let known = |alike: &Alike| alike.outline.iter().copied().eq(given.outline());
        if let Some(place) = self.alike.iter().position(known) {
            return Ok(place);
        }
        let chosen = given.chosen(self.entity);
        let Some(allowed) = self.scope.writing(self.entity, &chosen)? else {
            self.scope.barred(self.entity);
            return Err(RepoError::forbidden(Vec::new()));
        };
        self.alike.push(Alike {
            outline: given.outline().collect(),
            chosen,
            allowed,
        });
        Ok(self.alike.len() - 1)
    }

    /// The whole row `given` becomes: what fills a column by itself, then what its caller's grants
    /// hold it to, then what they give. Beside it, the place in `alike` of what those like it share.
    pub(crate) fn row<E: Entity>(
        &mut self,
        given: Changeset,
    ) -> Result<(usize, Changeset), RepoError> {
        let (entity, place) = (self.entity, self.allowed(&given)?);
        let mut row = Changeset::default();
        let dates = entity.created_at.into_iter().chain(entity.updated_at);
        row.stamp(entity, dates, self.now);
        E::fill(&mut row);
        for (column, value) in &self.pinned {
            row.fill(*column, value.clone());
        }
        row.put_given(entity, given);
        let said = row.columns();
        let unsaid = entity.columns.iter().filter(|column| column.granted);
        let unsaid: Vec<_> = unsaid
            .filter(|column| !said.contains(&column.name))
            .collect();
        match self.scope {
            RepoScope::Everyone => {
                for column in unsaid {
                    row.fill(column.name, Value::Refused(column.sql, UNSAID));
                }
            }
            RepoScope::Caller(_) if unsaid.is_empty() => {}
            RepoScope::Caller(_) => {
                let unsaid: Vec<ColumnName> = unsaid.iter().map(|column| column.name).collect();
                return Err(self.scope.undecided(entity, &unsaid));
            }
        }
        let Alike {
            chosen, allowed, ..
        } = &self.alike[place];
        // Sent, it would meet the unique keys first, and tell of one held out of its caller's reach.
        if allowed.excludes(&row) {
            return Err(self.scope.outside(entity, chosen));
        }
        Ok((place, row))
    }
}
