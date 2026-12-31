//! [`Repo`] — the one door to an entity's rows.

use std::marker::PhantomData;

use nest_rs_authz::{Action, ActionMarker};
use nest_rs_database::__private::{
    BelongsToMany, Condition, Entity, Granted, Insertable, IntoNewRow, KeyValue, Link, Loadable,
    Relation, RelationKind, SoftDeletable, Writable,
};

use crate::error::RepoError;
use crate::repo_delete_many::RepoDeleteMany;
use crate::repo_deletion::RepoDeletion;
use crate::repo_insert::RepoInsert;
use crate::repo_insert_many::RepoInsertMany;
use crate::repo_insert_many_or_existing::RepoInsertManyOrExisting;
use crate::repo_load::RepoLoad;
use crate::repo_scope::RepoScope;
use crate::repo_select::RepoSelect;
use crate::repo_sync::RepoSync;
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

    /// `rows` become rows of its caller's, as a loop of [`insert`](Self::insert) in the order given
    /// would make them, a thousand a statement at most: all of them stand, or none. Each is answered
    /// as the database keeps it, at the place it was given.
    ///
    /// What one row alone says goes on its `New…`, and a column it leaves out takes the default its
    /// entity or its table says; what every row says goes on the call. In a list where some say more,
    /// each other is one by `.into()`.
    ///
    /// ```
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Line {
    ///     id: i64,
    ///     name: String,
    ///     #[column(default)]
    ///     position: i32,
    /// }
    ///
    /// async fn imported(lines: Vec<NewLine>) -> Result<Vec<Line>, RepoError> {
    ///     Repo::<Line>::insert_many(lines).await
    /// }
    ///
    /// async fn copied(names: Vec<(String, Option<i32>)>) -> Result<Vec<Line>, RepoError> {
    ///     let lines = names.into_iter().map(|(name, position)| {
    ///         NewLine { name }.set_if_some(Line::position, position)
    ///     });
    ///     Repo::<Line>::insert_many(lines).await
    /// }
    /// ```
    ///
    /// A refusal names the row it is of, `rows[17]`, counted from 0, where it can: what the server
    /// refuses of several rows at once, a unique key or a check, names none.
    ///
    /// A statement holds rows that say the same columns, so the keys the database gives need not
    /// follow the order the rows were given in. A row holding an `expression!` goes in a statement of
    /// its own: said on the call, it costs one a row.
    pub fn insert_many<N: IntoNewRow<E, Granted>>(
        rows: impl IntoIterator<Item = N>,
    ) -> RepoInsertMany<E, Granted> {
        RepoInsertMany::new(RepoScope::Caller(Action::Create), rows)
    }

    /// Link the row whose key is `id` to each of `links` by `relation`: the key of a row, or a [`Link`] to it
    /// saying what the link holds. One linked already stands as it is, and each link is answered, in the order
    /// given. A row given twice is linked once, by the first.
    ///
    /// Both ends are live rows its caller may read, or the whole is refused: a key to one that is not is a
    /// [`RepoError::UnknownReference`]. A link is written as any row of its entity is, under the grants of its caller.
    ///
    /// Where a link they may not read holds the pair, or one deleted that its key still counts, the write is a
    /// [`RepoError::UniqueViolation`]: it tells that a link is there, and nothing of it. An `attach` and a
    /// [`sync`](Self::sync) of one row at once may wait for each other, and one of them is then a
    /// [`RepoError::SerializationFailure`], which [`retry_on_conflict`](crate::retry::retry_on_conflict) runs again.
    ///
    /// `relation` is written through where the two columns of its links and those its filter holds to one
    /// value are together their key, or a unique index's, and it asks nothing more: `owners`, of a
    /// `Membership` keyed by its project, its person and its role. Each link made says those values. Any
    /// other is read alone, and refused before anything is sent.
    ///
    /// ```
    /// use nest_rs_database::__private::{BelongsTo, BelongsToMany, Link};
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Post {
    ///     id: i64,
    ///     tags: BelongsToMany<Tag, PostTag>,
    /// }
    ///
    /// #[entity]
    /// struct Tag {
    ///     id: i64,
    /// }
    ///
    /// #[entity]
    /// struct PostTag {
    ///     #[column(key)]
    ///     post_id: i64,
    ///     post: BelongsTo<Post>,
    ///     #[column(key)]
    ///     tag_id: i64,
    ///     tag: BelongsTo<Tag>,
    ///     #[column(default)]
    ///     position: i32,
    /// }
    ///
    /// # async fn file(post: i64, tags: Vec<i64>, old: i64) -> Result<(), RepoError> {
    /// Repo::attach(Post::tags, post, [Link::to(old).set(PostTag::position, 9)]).await?;
    /// Repo::detach(Post::tags, post, [old]).await?;
    /// // Those a form says, in its order, and no other.
    /// let links = tags.into_iter().zip(0..).map(|(tag, at)| Link::to(tag).set(PostTag::position, at));
    /// let synced = Repo::sync(Post::tags, post, links).await?;
    /// println!("{} new, {} gone", synced.attached.len(), synced.detached.len());
    /// # Ok(())
    /// # }
    /// ```
    pub fn attach<T: Entity, L: Entity>(
        relation: Relation<E, BelongsToMany<T, L>>,
        id: E::Key,
        links: impl IntoIterator<Item = impl Into<Link<T::Key, L>>>,
    ) -> RepoInsertManyOrExisting<L> {
        let of = relation.links_of(id);
        let links = of.given(links);
        RepoInsertManyOrExisting::of(RepoScope::Caller(Action::Create), &of, links)
    }

    /// Erase the links by which `relation` reaches the rows whose keys are `to` from the one whose key is `id`,
    /// deleted already or not. It answers how many they were.
    ///
    /// They are links whose row its caller may read at either end, and the number tells of no other.
    /// `relation` is one that [`attach`](Self::attach) writes through.
    pub fn detach<T: Entity, L: Entity>(
        relation: Relation<E, BelongsToMany<T, L>>,
        id: E::Key,
        to: impl IntoIterator<Item = T::Key>,
    ) -> RepoDeleteMany<L> {
        let to = to.into_iter().flat_map(KeyValue::into_values).collect();
        let of = relation.links_of(id);
        let found = of.found_between(to);
        RepoDeleteMany::of(
            RepoScope::Caller(Action::Delete),
            RepoDeletion::Erase,
            &of,
            found,
        )
    }

    /// Make `links` those by which `relation` reaches rows from the one whose key is `id`: those left out are
    /// erased, those that say something else changed, and those that do not stand yet made.
    ///
    /// It is whole or not at all, and two of one row run one after the other. `repeatable read` is refused, since
    /// the second would read the links of before the first. An `attach` of the row at once, or a session that
    /// erases a link as it is changed, may leave it a [`RepoError::SerializationFailure`], worth another run.
    ///
    /// What a [`Link`] does not say, or says as it stands, is not written, but a column its caller may not read,
    /// whose value a refusal would tell. A link they may not read, or to a row they may not, is neither touched
    /// nor told, but by the [`RepoError::UniqueViolation`] of one given over it, as [`attach`](Self::attach)
    /// says. One they may read, and not erase or change, is a [`RepoError::Forbidden`]. `relation` is one that
    /// [`attach`](Self::attach) writes through, and a refusal is of the link at its place among those given.
    ///
    /// ```
    /// # use nest_rs_database::__private::{BelongsTo, BelongsToMany};
    /// # use nest_rs_orm::__private::{Repo, RepoError};
    /// # use nest_rs_orm_macros::entity;
    /// # #[entity]
    /// # struct Post { id: i64, tags: BelongsToMany<Tag, PostTag> }
    /// # #[entity]
    /// # struct Tag { id: i64 }
    /// # #[entity]
    /// # struct PostTag {
    /// #     #[column(key)]
    /// #     post_id: i64,
    /// #     post: BelongsTo<Post>,
    /// #     #[column(key)]
    /// #     tag_id: i64,
    /// #     tag: BelongsTo<Tag>,
    /// # }
    /// # async fn file(post: i64, tags: Vec<i64>) -> Result<(), RepoError> {
    /// Repo::sync(Post::tags, post, tags).await?;
    /// // None at all, whose type nothing else says.
    /// Repo::sync(Post::tags, post, Vec::<i64>::new()).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn sync<T: Entity, L: Writable>(
        relation: Relation<E, BelongsToMany<T, L>>,
        id: E::Key,
        links: impl IntoIterator<Item = impl Into<Link<T::Key, L>>>,
    ) -> RepoSync<E, L>
    where
        E: Writable,
    {
        let of = relation.links_of(id);
        let links = of.given(links);
        RepoSync::new(RepoScope::Caller(Action::Create), of, links)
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
