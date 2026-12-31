//! [`RepoUnscoped`] — an entity's rows, whoever asks.

use std::marker::PhantomData;

use nest_rs_database::__private::{
    BelongsToMany, Condition, Entity, Groupable, Insertable, IntoNewRow, KeyValue, Lengthens, Link,
    Loadable, NullsSaid, OfSelect, OrderBy, Relation, RelationKind, RowCondition, RowCount, Rows,
    Selectable, SoftDeletable, Subquery, UnionRow, Writable,
};

use crate::error::RepoError;
use crate::repo_aggregate::RepoAggregate;
use crate::repo_chunks::RepoChunks;
use crate::repo_delete_many::RepoDeleteMany;
use crate::repo_deletion::RepoDeletion;
use crate::repo_group_by::RepoGroupBy;
use crate::repo_insert::RepoInsert;
use crate::repo_insert_many::RepoInsertMany;
use crate::repo_insert_many_or_existing::RepoInsertManyOrExisting;
use crate::repo_load::RepoLoad;
use crate::repo_lock::RepoLock;
use crate::repo_scope::RepoScope;
use crate::repo_select::RepoSelect;
use crate::repo_sync::RepoSync;
use crate::repo_union::{RepoUnion, UnionSide};
use crate::repo_update::RepoUpdate;
use crate::repo_update_many::RepoUpdateMany;

const EVERYONE: RepoScope = RepoScope::Everyone;

/// Everyone's rows of `E`, by the methods of [`Repo`](crate::repo::Repo): what each does is said
/// there, and here it asks no one's rules.
///
/// For a job that works for no one, a read before anyone is known (the user a credential names),
/// one that must see the rows its caller may not (whether a slug is taken), and what an app keeps
/// on a row whatever its caller may do (when they were last seen).
#[must_use = "it reads and writes nothing until it is asked to"]
pub struct RepoUnscoped<E>(pub(crate) PhantomData<fn() -> E>);

impl<E: Entity> RepoUnscoped<E> {
    fn live(self) -> RepoSelect<E> {
        RepoSelect::new(EVERYONE)
    }

    /// The live rows, and those deleted among them.
    pub fn with_tombstones(self) -> RepoSelect<E>
    where
        E: SoftDeletable,
    {
        self.live().with_deleted()
    }

    /// The live rows meeting `condition`; `None` for all of them.
    pub fn filter(self, condition: impl RowCondition<E>) -> RepoSelect<E> {
        self.live().filter(condition)
    }

    /// The live rows in `order`.
    pub fn order_by<N: NullsSaid>(self, order: OrderBy<E, N>) -> RepoSelect<E> {
        self.live().order_by(order)
    }

    /// At most `limit` live rows; `None` for all of them.
    pub fn limit(self, limit: impl RowCount) -> RepoSelect<E> {
        self.live().limit(limit)
    }

    /// The live rows past the first `offset`; `None` for none skipped.
    pub fn offset(self, offset: impl RowCount) -> RepoSelect<E> {
        self.live().offset(offset)
    }

    /// Each live row, and beside it what `member` adds to it.
    pub fn with<M: Lengthens<E, E>>(self, member: M) -> RepoSelect<E, M::Row> {
        self.live().with(member)
    }

    /// `values` of each live row, in the place of the row.
    pub fn select<V: Selectable<E>>(self, values: V) -> RepoSelect<E, V::Value> {
        self.live().select(values)
    }

    /// What the live rows add up to.
    pub fn aggregate<V: Selectable<Rows<E>>>(self, values: V) -> RepoAggregate<V::Value> {
        self.live().aggregate(values)
    }

    /// The live rows, group by group.
    pub fn group_by<K: Groupable<E>>(self, keys: K) -> RepoGroupBy<E, K::Value> {
        self.live().group_by(keys)
    }

    /// How many live rows there are.
    pub fn count(self) -> RepoAggregate<u64> {
        self.live().count()
    }

    /// Whether there is a live row.
    pub fn exists(self) -> RepoAggregate<bool> {
        self.live().exists()
    }

    /// The live rows and those `other` answers, two alike among them all being one.
    pub fn union(self, other: impl UnionSide<E>) -> RepoUnion<E, E>
    where
        E: UnionRow,
    {
        self.live().union(other)
    }

    /// The live rows and those `other` answers, each of them.
    pub fn union_all(self, other: impl UnionSide<E>) -> RepoUnion<E, E>
    where
        E: UnionRow,
    {
        self.live().union_all(other)
    }

    /// The live rows that `relation` reaches from the one whose key is `parent`, a live one too.
    pub fn of<P, K>(self, relation: Relation<P, K>, parent: P::Key) -> RepoSelect<E>
    where
        P: Entity,
        K: RelationKind<To: OfSelect<E>>,
    {
        self.live().of(relation, parent)
    }

    /// `rows`, one or a list of them, and beside each what `relation` adds to it.
    pub fn load<L, K, R>(self, rows: L, relation: Relation<E, K, R>) -> RepoLoad<E, L, K, R>
    where
        L: Loadable<K::Added<R>, Of = E>,
        K: RelationKind,
        R: Send + 'static,
    {
        RepoLoad::new(EVERYONE, rows, relation)
    }

    /// The live rows, `size` at a time, in the order of the key.
    pub fn chunks(self, size: u64) -> RepoChunks<E>
    where
        E: Writable,
    {
        self.live().chunks(size)
    }

    /// The live rows, held until the transaction ends.
    pub fn for_update(self) -> RepoLock<E>
    where
        E: Writable,
    {
        self.live().for_update()
    }

    /// The live rows, kept as they are until the transaction ends.
    pub fn for_share(self) -> RepoLock<E>
    where
        E: Writable,
    {
        self.live().for_share()
    }

    /// Every live row.
    pub async fn all(self) -> Result<Vec<E>, RepoError> {
        self.live().all().await
    }

    /// The first live row.
    pub async fn one(self) -> Result<Option<E>, RepoError> {
        self.live().one().await
    }

    /// The live row whose key is `id`.
    pub async fn find_by_id(self, id: E::Key) -> Result<Option<E>, RepoError> {
        self.live().find_by_id(id).await
    }

    /// `new` becomes a row, which says each column marked `granted` or `tenant` itself, by `.set`.
    pub fn insert(self, new: impl Insertable<Entity = E>) -> RepoInsert<E, ()> {
        RepoInsert::new(EVERYONE, new)
    }

    /// `rows` become rows, each of which, or `.set` on the call, says what `insert` asks it to.
    pub fn insert_many<N: IntoNewRow<E, ()>>(
        self,
        rows: impl IntoIterator<Item = N>,
    ) -> RepoInsertMany<E, ()> {
        RepoInsertMany::new(EVERYONE, rows)
    }

    /// Link the row whose key is `id` to each of `links` by `relation`: the key of a row, or a [`Link`] to it
    /// saying what the link holds. One linked already stands as it is, and each link is answered, in the order
    /// given.
    ///
    /// Both ends are live rows, or it is a [`RepoError::ForeignKeyViolation`]; the rest is as
    /// [`Repo::attach`](crate::repo::Repo::attach) says.
    pub fn attach<T: Entity, L: Entity>(
        self,
        relation: Relation<E, BelongsToMany<T, L>>,
        id: E::Key,
        links: impl IntoIterator<Item = impl Into<Link<T::Key, L, ()>>>,
    ) -> RepoInsertManyOrExisting<L, ()> {
        let of = relation.links_of(id);
        let links = of.given(links);
        RepoInsertManyOrExisting::of(EVERYONE, &of, links)
    }

    /// Erase the links by which `relation` reaches the rows whose keys are `to` from the one whose key is `id`,
    /// deleted already or not. It answers how many they were.
    ///
    /// `relation` is one that [`attach`](Self::attach) writes through.
    pub fn detach<T: Entity, L: Entity>(
        self,
        relation: Relation<E, BelongsToMany<T, L>>,
        id: E::Key,
        to: impl IntoIterator<Item = T::Key>,
    ) -> RepoDeleteMany<L> {
        let to = to.into_iter().flat_map(KeyValue::into_values).collect();
        let of = relation.links_of(id);
        let found = of.found_between(to);
        RepoDeleteMany::of(EVERYONE, RepoDeletion::Erase, &of, found)
    }

    /// Make `links` those by which `relation` reaches rows from the one whose key is `id`: those left out are
    /// erased, those that say something else changed, and those that do not stand yet made.
    ///
    /// The rest is as [`Repo::sync`](crate::repo::Repo::sync) says.
    pub fn sync<T: Entity, L: Writable>(
        self,
        relation: Relation<E, BelongsToMany<T, L>>,
        id: E::Key,
        links: impl IntoIterator<Item = impl Into<Link<T::Key, L, ()>>>,
    ) -> RepoSync<E, L>
    where
        E: Writable,
    {
        let of = relation.links_of(id);
        let links = of.given(links);
        RepoSync::new(EVERYONE, of, links)
    }

    /// The live row whose key is `id`, to change.
    pub fn update(self, id: E::Key) -> RepoUpdate<E> {
        RepoUpdate::new(EVERYONE, id)
    }

    /// Every live row meeting `condition`, to change.
    pub fn update_many(self, condition: Condition<E>) -> RepoUpdateMany<E> {
        RepoUpdateMany::new(EVERYONE, condition)
    }

    /// Erase the row whose key is `id`, deleted already or not.
    pub async fn delete(self, id: E::Key) -> Result<(), RepoError> {
        RepoDeletion::Erase.of_one::<E>(EVERYONE, id).await?;
        Ok(())
    }

    /// Erase every row meeting `condition`, deleted already or not: what a job purges.
    pub fn delete_many(self, condition: Condition<E>) -> RepoDeleteMany<E> {
        RepoDeleteMany::new(EVERYONE, RepoDeletion::Erase, condition)
    }

    /// Delete the row whose key is `id`, which stays.
    pub async fn soft_delete(self, id: E::Key) -> Result<(), RepoError>
    where
        E: SoftDeletable,
    {
        RepoDeletion::Stamp.of_one::<E>(EVERYONE, id).await?;
        Ok(())
    }

    /// Delete every live row meeting `condition`, which stay.
    pub fn soft_delete_many(self, condition: Condition<E>) -> RepoDeleteMany<E>
    where
        E: SoftDeletable,
    {
        RepoDeleteMany::new(EVERYONE, RepoDeletion::Stamp, condition)
    }

    /// Give back the deleted row whose key is `id`, and the rows its delete took.
    pub async fn restore(self, id: E::Key) -> Result<E, RepoError>
    where
        E: SoftDeletable,
    {
        let row = RepoDeletion::Restore.of_one(EVERYONE, id).await?;
        row.ok_or(RepoError::NotFound)
    }

    /// Give back every deleted row meeting `condition`.
    pub fn restore_many(self, condition: Condition<E>) -> RepoDeleteMany<E>
    where
        E: SoftDeletable,
    {
        RepoDeleteMany::new(EVERYONE, RepoDeletion::Restore, condition)
    }
}

impl<E: Entity> UnionSide<E> for RepoUnscoped<E> {
    fn side(self) -> Subquery {
        self.live().side()
    }
}
