//! [`RepoDeletion`] — what a delete, or what undoes one, does to the rows its caller reaches, and to
//! those that point to them.

use std::iter;

use nest_rs_database::__private::{
    Changeset, Criteria, Entity, EntityInfo, Lease, OnDelete, RelationInfo, RowFilter, RowReader,
    Statement, Timestamp, Value, keyed, over, pointing_to,
};

use crate::error::RepoError;
use crate::repo_scope::RepoScope;
use crate::repo_write::{RepoWrite, unfound};

/// What becomes of the rows a delete finds. Those that point to them follow, as the relation of
/// each says and whosever they are: their tables' foreign keys see to the ones that point to a row
/// erased, and a [`Walk`] to the others.
#[derive(Clone, Copy)]
pub(crate) enum RepoDeletion {
    /// They are gone, those deleted already among them.
    Erase,
    /// They are gone, and one deleted already is left.
    EraseLive,
    /// They stay, deleted since an instant.
    Stamp,
    /// They were deleted, and are live again.
    Restore,
}

impl RepoDeletion {
    /// The statement it starts with, on the rows of `entity` that `asked` asks for among those
    /// `reached`, the live ones, or as many as are deleted.
    pub(crate) fn statement(
        self,
        entity: &'static EntityInfo,
        reached: RowFilter,
        asked: Criteria,
        at: Timestamp,
    ) -> Statement {
        match self {
            Self::Erase => Statement::delete(entity, reached.with_deleted(), asked),
            Self::EraseLive => Statement::delete(entity, reached, asked),
            Self::Stamp => Statement::soft_delete(entity, reached, asked, at, &pointing_to(entity)),
            Self::Restore => {
                let reached = reached.deleted_alone();
                Statement::restore(entity, reached, asked, at, &pointing_to(entity))
            }
        }
    }

    /// Do it to them, then to the rows that point to them, and answer how many they were.
    pub(crate) async fn run(
        self,
        lease: &mut Lease,
        entity: &'static EntityInfo,
        reached: RowFilter,
        asked: Criteria,
    ) -> Result<u64, RepoError> {
        let at = Timestamp::now();
        let first = self.statement(entity, reached, asked, at);
        match self {
            Self::Erase | Self::EraseLive => Ok(lease.run(&first).await?),
            Self::Stamp => Walk { lease, at }.stamp(entity, first).await,
            Self::Restore => Walk { lease, at }.restore(entity, first).await,
        }
    }

    /// Do it to the row of `E` whose key is `id`, where `scope` reaches it. One it leaves as it
    /// stands, or gives back, is answered.
    pub(crate) async fn of_one<E: Entity>(
        self,
        scope: RepoScope,
        id: E::Key,
    ) -> Result<Option<E>, RepoError> {
        Box::pin(self.run_one(scope, id)).await
    }

    async fn run_one<E: Entity>(
        self,
        scope: RepoScope,
        id: E::Key,
    ) -> Result<Option<E>, RepoError> {
        let (write, entity) = (RepoWrite::begin().await?, E::info());
        let mut asked = Criteria::default();
        asked.filter(keyed::<E>(id));
        let reached = scope.filter(entity, [&asked])?;
        if reached.is_never() {
            scope.barred(entity);
            return write.ended(Err(RepoError::NotFound));
        }
        let work = async |lease: &mut Lease| {
            let done = self.run(lease, entity, reached.clone(), asked.clone());
            let stands = match (self, done.await?) {
                (Self::Erase | Self::EraseLive, 0) => {
                    return Err(unfound(lease, scope, entity, asked).await);
                }
                (Self::Erase | Self::EraseLive | Self::Stamp, 1) => return Ok(None),
                // One found live since then was not theirs to delete.
                (Self::Stamp, 0) => reached.deleted_alone(),
                (Self::Restore, 0) => reached,
                // Its caller reached it deleted, and their grant may ask that it is.
                (Self::Restore, 1) => RowFilter::unscoped(),
                _ => {
                    let name = entity.name;
                    let said = format!("several rows of `{name}` hold the key it is found by");
                    return Err(RepoError::other(said));
                }
            };
            let stands = Statement::rows(entity, stands, asked.clone());
            match lease.one(stands, entity, E::read).await? {
                None => Err(unfound(lease, scope, entity, asked).await),
                row => Ok(row),
            }
        };
        write.run(work).await
    }
}

/// A soft delete, or what undoes one, going on from the rows its caller reaches to those that point
/// to them, then to those that point to these: all of it at one instant, by which the second finds
/// what the first deleted, and none of what was deleted before.
struct Walk<'l> {
    lease: &'l mut Lease,
    at: Timestamp,
}

/// The key of a row, a value for each of its columns.
type Key = Vec<Value>;

/// What a row holds in each column others point to one of its table by, as `pointing_to` orders them.
type PointedBy = Vec<Value>;

/// A row given back.
struct Restored {
    key: Key,
    /// Since when it was deleted.
    since: Timestamp,
    by: PointedBy,
}

/// What `by` holds in the column at `place`, where some row may point to it.
fn held_at(by: &PointedBy, place: usize) -> Option<Value> {
    let held = by.get(place).cloned();
    held.filter(|held| !matches!(held, Value::Null(_)))
}

/// Whether deleting the row that `relation`, one of `from`'s, points to deletes the one pointing.
fn cascades(from: &EntityInfo, relation: &RelationInfo) -> bool {
    relation.on_delete == OnDelete::Cascade && from.deleted_at.is_some()
}

impl Walk<'_> {
    /// Go on from the rows of `entity` that `first` deletes, and answer how many they were.
    async fn stamp(
        &mut self,
        entity: &'static EntityInfo,
        first: Statement,
    ) -> Result<u64, RepoError> {
        let mut taken = Vec::new();
        let count = self.stamped(entity, first, &mut taken).await?;
        let mut held = Vec::new();
        while let Some((entity, rows)) = taken.pop() {
            for (place, (_, pointers)) in pointing_to(entity).into_iter().enumerate() {
                let keys: Vec<Value> = rows.iter().filter_map(|by| held_at(by, place)).collect();
                for (from, relation) in pointers {
                    let mut asked = Criteria::default();
                    asked.pointing(from, relation, keys.clone());
                    if cascades(from, relation) {
                        let every = RowFilter::unscoped();
                        let next = RepoDeletion::Stamp.statement(from, every, asked, self.at);
                        self.stamped(from, next, &mut taken).await?;
                    } else if relation.on_delete == OnDelete::SetNull {
                        self.emptied(from, relation, asked).await?;
                    } else {
                        held.push((from, relation, asked));
                    }
                }
            }
        }
        // Asked last: a row deleted with the one it points to holds nothing.
        for (from, relation, asked) in held {
            let points = Statement::exists(from, RowFilter::unscoped(), asked);
            if self.holds(points).await? {
                return Err(relation.held(from).into());
            }
        }
        Ok(count)
    }

    /// Delete the rows of `entity` that `stamp` finds, answer how many they were, and leave what
    /// other rows may point to them by in `taken`.
    async fn stamped(
        &mut self,
        entity: &'static EntityInfo,
        stamp: Statement,
        taken: &mut Vec<(&'static EntityInfo, Vec<PointedBy>)>,
    ) -> Result<u64, RepoError> {
        let pointed = pointing_to(entity).len();
        if pointed == 0 {
            return Ok(self.lease.run(&stamp).await?);
        }
        let read = |row: &mut RowReader<'_>| (0..pointed).map(|_| row.value()).collect();
        let rows: Vec<PointedBy> = self.lease.answered(stamp, read).await?;
        let count = rows.len() as u64;
        if !rows.is_empty() {
            taken.push((entity, rows));
        }
        Ok(count)
    }

    /// Empty the key of `relation` in the rows of `from` that `asked` asks for, deleted or not: one
    /// given back later points to nothing.
    async fn emptied(
        &mut self,
        from: &'static EntityInfo,
        relation: &RelationInfo,
        asked: Criteria,
    ) -> Result<(), RepoError> {
        let (key, mut changes) = (&from.columns[relation.key], Changeset::default());
        changes.fill(key.name, Value::Null(key.sql));
        if let Some(updated) = from.updated_at {
            changes.fill(from.columns[updated].name, Value::Timestamp(self.at));
        }
        let every = RowFilter::unscoped().with_deleted();
        let empty = Statement::update_many(from, every, asked, changes);
        self.lease.run(&empty).await?;
        Ok(())
    }

    /// Go on from the rows of `entity` that `first` gives back, and answer how many they were.
    async fn restore(
        &mut self,
        entity: &'static EntityInfo,
        first: Statement,
    ) -> Result<u64, RepoError> {
        let rows = self.restored(entity, first).await?;
        if rows.is_empty() {
            return Ok(0);
        }
        let count = rows.len() as u64;
        let asked: Vec<Key> = rows.iter().map(|row| row.key.clone()).collect();
        let mut others: Vec<(&'static EntityInfo, Vec<Key>)> = Vec::new();
        let mut depth = vec![(entity, rows)];
        while let Some((entity, rows)) = depth.pop() {
            for (place, (_, pointers)) in pointing_to(entity).into_iter().enumerate() {
                for (from, relation) in pointers {
                    if !cascades(from, relation) {
                        continue;
                    }
                    let rows = rows.iter();
                    let rows = rows.filter_map(|row| Some((held_at(&row.by, place)?, row.since)));
                    let pointed = pointing_to(from);
                    let next = Statement::restore_pointing(from, relation, rows, self.at, &pointed);
                    let rows = self.restored(from, next).await?;
                    if rows.is_empty() {
                        continue;
                    }
                    let keys = rows.iter().map(|row| row.key.clone());
                    match others.iter_mut().find(|(of, _)| of.id == from.id) {
                        Some((_, held)) => held.extend(keys),
                        None => others.push((from, keys.collect())),
                    }
                    depth.push((from, rows));
                }
            }
        }
        self.hold_back(&others).await?;
        for (entity, keys) in iter::once((entity, asked)).chain(others) {
            for over in over(entity) {
                if self.holds(Statement::dangling(entity, &keys, over)).await? {
                    let (from, relation) = over.0;
                    return Err(relation.dangling(from).into());
                }
            }
        }
        Ok(count)
    }

    /// Delete again each row of `others` that a cascade deletes with one which stays deleted, then
    /// those one held so holds back in turn: they come back with it.
    async fn hold_back(
        &mut self,
        others: &[(&'static EntityInfo, Vec<Key>)],
    ) -> Result<(), RepoError> {
        loop {
            let mut held = false;
            for (entity, keys) in others {
                let over = over(entity).into_iter();
                for over in over.filter(|((from, by), _)| cascades(from, by)) {
                    if self.holds(Statement::dangling(entity, keys, over)).await? {
                        let hold = Statement::held_back(entity, keys, over);
                        held |= self.lease.run(&hold).await? > 0;
                    }
                }
            }
            if !held {
                return Ok(());
            }
        }
    }

    /// The rows of `entity` that `restore` gives back.
    async fn restored(
        &mut self,
        entity: &'static EntityInfo,
        restore: Statement,
    ) -> Result<Vec<Restored>, RepoError> {
        let pointed = pointing_to(entity).len();
        let read = |row: &mut RowReader<'_>| {
            let key = entity.key.iter().map(|_| row.value());
            Ok(Restored {
                key: key.collect::<Result<_, _>>()?,
                since: row.read()?,
                by: (0..pointed)
                    .map(|_| row.value())
                    .collect::<Result<_, _>>()?,
            })
        };
        Ok(self.lease.answered(restore, read).await?)
    }

    /// Whether `asked` answers so.
    async fn holds(&mut self, asked: Statement) -> Result<bool, RepoError> {
        Ok(self.lease.computed(asked, |row| row.read()).await?)
    }
}
