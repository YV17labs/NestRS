//! [`RepoScope`] — whose rows a statement of `Repo` reaches, read off the unit it runs in.

use std::any::TypeId;
use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use nest_rs_authz::__private::{row_condition, visitors_read_unnamed};
use nest_rs_authz::{Action, current_ability};
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{EntityInfo, ErasedCondition, RowFilter};
use nest_rs_database::{ExecutorScope, current_executor_scope};

use crate::error::RepoError;

/// Whose rows a statement reaches: every statement of `Repo` is written from one.
#[derive(Clone, Copy)]
pub(crate) enum RepoScope {
    /// Those its caller may reach by an action.
    Caller(Action),
    /// Everyone's, which a method says in its name.
    Everyone,
}

impl RepoScope {
    /// The live rows of `entity` it reaches in the unit running here, and for a delete the ones
    /// deleted already.
    pub(crate) fn filter(self, entity: &'static EntityInfo) -> Result<RowFilter, RepoError> {
        let Self::Caller(action) = self else {
            return Ok(RowFilter::unscoped());
        };
        let filter = RowFilter::scoped(reached(action, entity)?, readable);
        Ok(match action {
            Action::Delete => filter.with_deleted(),
            _ => filter,
        })
    }
}

/// What a row of an entity a relation reaches is held to: what its caller may read.
fn readable(entity: &'static EntityInfo) -> ErasedCondition {
    reached(Action::Read, entity).unwrap_or_else(|_| ErasedCondition::never())
}

const NOBODY: &str = "a job works for no one, so nothing says which rows it reaches: name the \
                      `unscoped` form of what it asks, or run it under `with_ability`";

/// What a row of `entity` meets for the caller of the unit running here to reach it by
/// `action`: nothing does where no rule of theirs says so.
fn reached(action: Action, entity: &'static EntityInfo) -> Result<ErasedCondition, RepoError> {
    let held = match current_ability() {
        Some(ability) => row_condition(&ability, action, entity),
        None if current_executor_scope() == Some(ExecutorScope::Job) => {
            return Err(RepoError::other(NOBODY));
        }
        None => None,
    };
    Ok(held.unwrap_or_else(|| {
        denying_all_rows(action, entity);
        ErasedCondition::never()
    }))
}

/// What the lines below said already, each of an entity and an action.
static SAID: Mutex<Option<HashSet<(TypeId, Action)>>> = Mutex::new(None);

/// Say why every row of `entity` is out of reach, the first time in this process: an empty
/// answer reads as a bug of the app's own, and its caller is told nothing more.
fn denying_all_rows(action: Action, entity: &'static EntityInfo) {
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if !said.get_or_insert_default().insert((entity.id, action)) {
        return;
    }
    let scope = current_executor_scope().map(ExecutorScope::as_str);
    macro_rules! warned {
        ($hint:literal, $said:literal) => {
            tracing::warn!(
                target: ORM,
                entity = %entity.table,
                action = action.as_str(),
                scope,
                hint = $hint,
                $said,
            )
        };
    }
    if current_ability().is_some() {
        warned!(
            "a statement or a relation reaches it, and no rule of the `AbilityFactory` opens it: \
             grant it there, or read it in a unit that is no caller's",
            "no rule of the caller's opens the entity — denying all rows"
        );
    } else if visitors_read_unnamed() {
        warned!(
            "a visitor reads only inside the unit naming its read, #[public(Read, Entity)]: a \
             nested GraphQL field or a relation's batch names none and takes no posture, so read \
             it in that unit, or answer it to a caller a token backs",
            "a visitor's read outside the unit naming it — denying all rows"
        );
    } else {
        warned!(
            "bind #[use_guards(AuthnGuard, AuthzGuard)], and declare what this unit reads: \
             #[authorize(Read, Entity)], or #[public(Read, Entity)] where a caller with no \
             credential is admitted; a websocket connection hook declares none, so read it in a \
             message",
            "no ambient Ability outside a worker job — denying all rows"
        );
    }
}
