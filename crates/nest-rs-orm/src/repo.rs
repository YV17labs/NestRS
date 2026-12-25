//! [`Repo`] — the one door to an entity's rows.

use std::marker::PhantomData;

use nest_rs_authz::{Action, ActionMarker};
use nest_rs_database::__private::{Condition, Entity, Insertable, SoftDeletable};

use crate::error::RepoError;
use crate::repo_insert::{Granted, RepoInsert};
use crate::repo_scope::RepoScope;
use crate::repo_select::RepoSelect;
use crate::repo_update::RepoUpdate;
use crate::repo_update_many::RepoUpdateMany;

/// The rows of `E`, in the unit of work running here: those its caller's rules let through, or,
/// where the word of a method ends in `unscoped`, everyone's. A row deleted is in neither, but
/// where a method says so.
///
/// Its caller is the one the unit's ability speaks for. Where no rule of theirs opens the entity,
/// or nothing says who they are, no row is reached, which is said once per entity at `warn`; and
/// a job, which works for no one, is refused what it does not say `unscoped`.
///
/// A write is judged by the statement that writes: it finds rows its caller may write, and leaves
/// rows they may write still, or it is [`Forbidden`](RepoError::Forbidden) and undone. Refused, or
/// dropped before it answered, it leaves its unit able only to roll back: a caller goes on past
/// one in an [`atomic`](fn@nest_rs_database::atomic) block.
pub struct Repo<E>(PhantomData<fn() -> E>);

impl<E: Entity> Repo<E> {
    /// The rows its caller may reach by `action`, `Read` for the most part: `Delete` reaches the
    /// ones deleted already too.
    pub fn scoped<A: ActionMarker>(action: A) -> RepoSelect<E> {
        let _: A = action;
        RepoSelect::new(RepoScope::Caller(A::ACTION))
    }

    /// The same rows, those deleted among them: an administrator's view of what was deleted, never
    /// a read that means to show what stands.
    pub fn with_tombstones<A: ActionMarker>(action: A) -> RepoSelect<E>
    where
        E: SoftDeletable,
    {
        Self::scoped(action).with_deleted()
    }

    /// Every live row, whoever asks: for a read before anyone is known (the user a credential
    /// names), one that must see the rows its caller may not (whether a slug is taken), and a job
    /// that works for no one.
    pub fn unscoped() -> RepoSelect<E> {
        RepoSelect::new(RepoScope::Everyone)
    }

    /// Every row, whoever asks, those deleted among them: for a job that empties what they held.
    pub fn with_tombstones_unscoped() -> RepoSelect<E>
    where
        E: SoftDeletable,
    {
        Self::unscoped().with_deleted()
    }

    /// Every row its caller may read.
    pub async fn all() -> Result<Vec<E>, RepoError> {
        Self::readable().all().await
    }

    /// The row whose key is `id`, where its caller may read it: one they may not is none, and
    /// nothing tells the two apart.
    pub async fn find_by_id(id: E::Key) -> Result<Option<E>, RepoError> {
        Self::readable().find_by_id(id).await
    }

    fn readable() -> RepoSelect<E> {
        RepoSelect::new(RepoScope::Caller(Action::Read))
    }

    /// `new` becomes a row of its caller's: what they are granted fills the columns `new` has not,
    /// their org's among them, and the row meets their `Create` grants or is not kept.
    pub fn insert(new: impl Insertable<Entity = E>) -> RepoInsert<E, Granted> {
        RepoInsert::new(RepoScope::Caller(Action::Create), new)
    }

    /// `new` becomes a row, whoever asks: for one written before anyone is known (the user a
    /// first sign-in makes) and for a job that works for no one. It says each column marked
    /// `granted` or `tenant` itself, by `.set`.
    pub fn insert_unscoped(new: impl Insertable<Entity = E>) -> RepoInsert<E, ()> {
        RepoInsert::new(RepoScope::Everyone, new)
    }

    /// The row whose key is `id`, for its caller to change where they may.
    pub fn update(id: E::Key) -> RepoUpdate<E> {
        RepoUpdate::new(RepoScope::Caller(Action::Update), id)
    }

    /// The live row whose key is `id`, whoever asks: for a job that works for no one, and for
    /// what an app keeps on a row whatever its caller may do (when they were last seen).
    pub fn update_unscoped(id: E::Key) -> RepoUpdate<E> {
        RepoUpdate::new(RepoScope::Everyone, id)
    }

    /// The rows meeting `condition` that its caller may change, all of them or none.
    pub fn update_many(condition: Condition<E>) -> RepoUpdateMany<E> {
        RepoUpdateMany::new(RepoScope::Caller(Action::Update), condition)
    }

    /// Every live row meeting `condition`, whoever asks: for a job that works for no one.
    pub fn update_many_unscoped(condition: Condition<E>) -> RepoUpdateMany<E> {
        RepoUpdateMany::new(RepoScope::Everyone, condition)
    }
}
