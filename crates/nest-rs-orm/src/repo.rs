//! [`Repo`] — the one door to an entity's rows.

use std::marker::PhantomData;

use nest_rs_authz::{Action, ActionMarker};
use nest_rs_database::__private::{
    Condition, Entity, Granted, Insertable, Loadable, Relation, RelationKind, SoftDeletable,
};

use crate::error::RepoError;
use crate::repo_delete_many::RepoDeleteMany;
use crate::repo_deletion::RepoDeletion;
use crate::repo_insert::RepoInsert;
use crate::repo_load::RepoLoad;
use crate::repo_scope::RepoScope;
use crate::repo_select::RepoSelect;
use crate::repo_unscoped::RepoUnscoped;
use crate::repo_update::RepoUpdate;
use crate::repo_update_many::RepoUpdateMany;

/// The rows of `E`, in the unit of work running here: those its caller's rules let through, or
/// everyone's behind [`unscoped`](Self::unscoped). A row deleted is in neither, but where a method
/// says so.
///
/// Its caller is the one the unit's ability speaks for. Where no rule of theirs opens the entity,
/// or nothing says who they are, no row is reached, which is said once per entity at `warn`; and
/// a job, which works for no one, is refused what it does not ask `unscoped`.
///
/// A write is judged by the statement that writes: it finds rows its caller may write, and leaves
/// rows they may write still, or it is [`Forbidden`](RepoError::Forbidden) and undone. Refused, or
/// dropped before it answered, it leaves its unit able only to roll back: a caller goes on past
/// one in an [`atomic`](fn@nest_rs_database::atomic) block. The row judged and answered is the one
/// the statement writes: what an `AFTER` trigger or a rule of the table changes next is not seen.
///
/// A key a write gives points to a live row its caller may read, or it is an
/// [`UnknownReference`](RepoError::UnknownReference).
pub struct Repo<E>(PhantomData<fn() -> E>);

impl<E: Entity> Repo<E> {
    /// The rows its caller may reach by `action`, `Read` for the most part: `Delete` reaches the
    /// ones deleted already too.
    pub fn scoped<A: ActionMarker>(action: A) -> RepoSelect<E> {
        let _: A = action;
        RepoSelect::new(RepoScope::Caller(A::ACTION))
    }

    /// The same rows, those deleted among them: an administrator's view of what was deleted, never
    /// a read that means to show what stands. What a relation reaches from them is live all the same.
    pub fn with_tombstones<A: ActionMarker>(action: A) -> RepoSelect<E>
    where
        E: SoftDeletable,
    {
        Self::scoped(action).with_deleted()
    }

    /// Everyone's rows, by the same methods: `Repo::<Post>::unscoped().update(id)`.
    pub fn unscoped() -> RepoUnscoped<E> {
        RepoUnscoped(PhantomData)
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

    /// `rows`, one or a list of them, and beside each what `relation` adds to it that its caller
    /// may read.
    pub fn load<L, K, R>(rows: L, relation: Relation<E, K, R>) -> RepoLoad<E, L, K, R>
    where
        L: Loadable<K::Added<R>, Of = E>,
        K: RelationKind,
        R: Send + 'static,
    {
        RepoLoad::new(RepoScope::Caller(Action::Read), rows, relation)
    }

    fn readable() -> RepoSelect<E> {
        RepoSelect::new(RepoScope::Caller(Action::Read))
    }

    /// `new` becomes a row of its caller's: what they are granted fills the columns `new` has not,
    /// their org's among them, and the row meets their `Create` grants or is not kept.
    pub fn insert(new: impl Insertable<Entity = E>) -> RepoInsert<E, Granted> {
        RepoInsert::new(RepoScope::Caller(Action::Create), new)
    }

    /// The row whose key is `id`, for its caller to change where they may.
    pub fn update(id: E::Key) -> RepoUpdate<E> {
        RepoUpdate::new(RepoScope::Caller(Action::Update), id)
    }

    /// The rows meeting `condition` that its caller may change, all of them or none.
    pub fn update_many(condition: Condition<E>) -> RepoUpdateMany<E> {
        RepoUpdateMany::new(RepoScope::Caller(Action::Update), condition)
    }

    /// Erase the row whose key is `id`, deleted already or not, where its caller may delete it. The
    /// foreign keys of the rows pointing to it say what becomes of them.
    pub async fn delete(id: E::Key) -> Result<(), RepoError> {
        let erased = RepoDeletion::Erase.of_one::<E>(RepoScope::Caller(Action::Delete), id);
        erased.await.map(drop)
    }

    /// Erase the rows meeting `condition`, deleted already or not, that its caller may delete.
    pub fn delete_many(condition: Condition<E>) -> RepoDeleteMany<E> {
        let caller = RepoScope::Caller(Action::Delete);
        RepoDeleteMany::new(caller, RepoDeletion::Erase, condition)
    }
}

/// Of an entity with a `deleted_at`, a deleted row stays, and no read finds it. Its relations say
/// what becomes of the rows that point to it, `on_delete`: those a `cascade` deletes with it are
/// not asked whose they are, and come back with it.
impl<E: Entity> Repo<E> {
    /// Delete the row whose key is `id`, which stays, where its caller may: one deleted already is
    /// left as it stands. Refused where a live row points to it by a key that says `restrict`.
    pub async fn soft_delete(id: E::Key) -> Result<(), RepoError>
    where
        E: SoftDeletable,
    {
        let deleted = RepoDeletion::Stamp.of_one::<E>(RepoScope::Caller(Action::Delete), id);
        deleted.await.map(drop)
    }

    /// Delete the live rows meeting `condition` that its caller may, which stay: all of them, or
    /// none where one is refused.
    pub fn soft_delete_many(condition: Condition<E>) -> RepoDeleteMany<E>
    where
        E: SoftDeletable,
    {
        let caller = RepoScope::Caller(Action::Delete);
        RepoDeleteMany::new(caller, RepoDeletion::Stamp, condition)
    }

    /// Give back the deleted row whose key is `id`, where its caller may delete it, and with it the
    /// rows its own delete took: a live one is answered as it stands. Refused where it points to a
    /// row that is deleted, and where a live one holds since a key no two do.
    pub async fn restore(id: E::Key) -> Result<E, RepoError>
    where
        E: SoftDeletable,
    {
        let row = RepoDeletion::Restore.of_one(RepoScope::Caller(Action::Delete), id);
        row.await?.ok_or(RepoError::NotFound)
    }

    /// Give back the deleted rows meeting `condition` that its caller may delete: all of them, or
    /// none where one is refused.
    pub fn restore_many(condition: Condition<E>) -> RepoDeleteMany<E>
    where
        E: SoftDeletable,
    {
        let caller = RepoScope::Caller(Action::Delete);
        RepoDeleteMany::new(caller, RepoDeletion::Restore, condition)
    }
}
