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
    pub(crate) now: Timestamp,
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
    /// What fills them beside what they are given, and what fills a column by itself.
    beside: Changeset,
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

    /// What the rows that say what `given` does share, by its place in `alike`, `filled` being what fills
    /// a column of them by itself.
    fn shared(&mut self, given: &Changeset, filled: &Changeset) -> Result<usize, RepoError> {
        let known = |alike: &Alike| alike.outline.iter().copied().eq(given.outline());
        if let Some(place) = self.alike.iter().position(known) {
            return Ok(place);
        }
        let entity = self.entity;
        let chosen = given.chosen(entity);
        let Some(allowed) = self.scope.writing(entity, &chosen)? else {
            self.scope.barred(entity);
            return Err(RepoError::forbidden(Vec::new()));
        };
        let mut beside = Changeset::default();
        let dates = entity.created_at.into_iter().chain(entity.updated_at);
        beside.stamp(entity, dates, self.now);
        for (column, value) in &self.pinned {
            beside.fill(*column, value.clone());
        }
        beside.beside(entity, given);
        let decided = |column| [&beside, given, filled].iter().any(|row| row.gives(column));
        let undecided = entity.columns.iter().filter(|column| column.granted);
        let undecided: Vec<_> = undecided.filter(|column| !decided(column.name)).collect();
        match self.scope {
            RepoScope::Everyone => {
                for column in undecided {
                    beside.fill(column.name, Value::Refused(column.sql, UNSAID));
                }
            }
            RepoScope::Caller(_) if undecided.is_empty() => {}
            RepoScope::Caller(_) => {
                let undecided: Vec<ColumnName> =
                    undecided.iter().map(|column| column.name).collect();
                return Err(self.scope.undecided(entity, &undecided));
            }
        }
        self.alike.push(Alike {
            outline: given.outline().collect(),
            chosen,
            allowed,
            beside,
        });
        Ok(self.alike.len() - 1)
    }

    /// The whole row `given` becomes: what fills a column by itself, then what its caller's grants
    /// hold it to, then what they give. Beside it, the place in `alike` of what those like it share.
    pub(crate) fn row<E: Entity>(
        &mut self,
        given: Changeset,
    ) -> Result<(usize, Changeset), RepoError> {
        let mut filled = Changeset::default();
        E::fill(&mut filled);
        let place = self.shared(&given, &filled)?;
        let Alike {
            chosen,
            allowed,
            beside,
            ..
        } = &self.alike[place];
        let row = given.completed(beside, filled);
        // Sent, it would meet the unique keys first, and tell of one held out of its caller's reach.
        if allowed.excludes(&row) {
            return Err(self.scope.outside(self.entity, chosen));
        }
        row.fits(self.entity)?;
        Ok((place, row))
    }
}
