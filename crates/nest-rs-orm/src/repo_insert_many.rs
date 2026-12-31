//! [`RepoInsertMany`] — many rows to insert.

use std::collections::HashSet;
use std::iter;
use std::marker::PhantomData;
use std::mem;
use std::pin::Pin;
use std::slice;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Changeset, ColumnName, Criteria, EngineError, Entity, EntityInfo, Granted, IntoNewRow, Key,
    Lease, RowFilter, RowReader, Settable, Statement, Timestamp, UniqueKey, Value, pointing_within,
};

use crate::error::RepoError;
use crate::fresh_rows::{Alike, FreshRows};
use crate::insertion::Insertion;
use crate::repo_insert::{Meeting, RepoInsert};
use crate::repo_insert_many_or_existing::RepoInsertManyOrExisting;
use crate::repo_insert_many_or_update::RepoInsertManyOrUpdate;
use crate::repo_insert_or_update::{RepoInsertOrUpdate, brought, updating};
use crate::repo_scope::RepoScope;
use crate::repo_write::RepoWrite;
use crate::upsertion::Upsertion;

/// Rows of `E` to insert, as [`Repo::insert_many`](crate::repo::Repo::insert_many) says. Awaited, it
/// answers each as the database keeps it, in the order they were given.
///
/// `W` says whose they are, as [`RepoInsert`]'s does.
#[must_use = "nothing is written until it is awaited"]
pub struct RepoInsertMany<E, W = Granted> {
    scope: RepoScope,
    rows: Vec<Changeset>,
    /// What is said of each of them, over what it says itself.
    said: Changeset,
    of: PhantomData<fn() -> (E, W)>,
}

/// How many rows a statement holds at most.
const MOST: usize = 1_000;

/// What the rows of a call do where a live one holds their key.
pub(crate) struct Meets {
    pub(crate) key: Vec<ColumnName>,
    /// Whether two rows of the call that say one key are refused, and not one row.
    pub(crate) once: bool,
    /// What its caller does to that one, `Read` or `Update`.
    pub(crate) action: Action,
    /// What `.set` says it becomes, once it said something.
    pub(crate) said: Option<Changeset>,
}

/// One row of the call, filled.
struct Fresh {
    /// Its place in the call.
    place: usize,
    /// The place of its [`Group`].
    group: usize,
    /// Whether it goes in a statement of its own.
    alone: bool,
    /// What it meets a live one by, where it does.
    key: Option<Vec<Value>>,
    row: Changeset,
}

impl Fresh {
    fn key(&self) -> Option<Key<'_>> {
        self.key.as_deref().map(Key)
    }
}

/// What the rows one statement may hold share.
struct Group {
    columns: Vec<ColumnName>,
    /// Those their caller chose.
    chosen: Vec<ColumnName>,
    allowed: RowFilter,
    /// The rows met that their caller reaches, where they meet any.
    met: Option<RowFilter>,
    /// What each row met becomes: none where they stand as they are.
    updates: Option<Changeset>,
}

/// The rows of a call, filled, and how they are sent.
struct Filled<E, W> {
    scope: RepoScope,
    now: Timestamp,
    meets: Option<Meets>,
    groups: Vec<Group>,
    /// Those each statement holds, in the order they are sent.
    pieces: Vec<Vec<Fresh>>,
    of: PhantomData<fn() -> (E, W)>,
}

/// What a statement answers of a row.
struct Wrote<E> {
    row: E,
    /// Its place among those the statement holds, where one of them gives what it holds.
    at: Option<usize>,
    /// Whether it was inserted.
    new: bool,
    kept: bool,
}

impl<E: Entity, W> RepoInsertMany<E, W> {
    pub(crate) fn new<N: IntoNewRow<E, W>>(
        scope: RepoScope,
        rows: impl IntoIterator<Item = N>,
    ) -> Self {
        Self::given(scope, rows.into_iter().map(IntoNewRow::given).collect())
    }

    pub(crate) fn given(scope: RepoScope, rows: Vec<Changeset>) -> Self {
        Self {
            scope,
            rows,
            said: Changeset::default(),
            of: PhantomData,
        }
    }

    /// `what`, a column or a group whole, becomes `value` in every row, whatever each says of it.
    pub fn set<V, S>(self, what: impl Settable<E, W, V, S>, value: V) -> Self {
        self.set_if_some(what, Some(value))
    }

    /// The same where there is a value, and nothing where there is none.
    pub fn set_if_some<V, S>(mut self, what: impl Settable<E, W, V, S>, value: Option<V>) -> Self {
        self.said.set_if_some(what, value);
        self
    }

    /// Each of them, or the live row already holding what it gives `key`, left as it stands.
    pub fn or_existing(self, key: impl UniqueKey<E>) -> RepoInsertManyOrExisting<E, W> {
        RepoInsertManyOrExisting::new(self, key)
    }

    /// Each of them, or the live row already holding what it gives `key`, updated.
    pub fn or_update(self, key: impl UniqueKey<E>) -> RepoInsertManyOrUpdate<E, W> {
        RepoInsertManyOrUpdate::new(self, key)
    }

    /// Its rows filled, each refused here for what an insert of it alone is, unsent.
    fn filled(self, meets: Option<Meets>) -> Result<Filled<E, W>, RepoError> {
        let (scope, entity) = (self.scope, E::info());
        let mut fresh = FreshRows::of(scope, entity);
        // The group of the rows that say the same columns, by their place in `fresh`.
        let (mut of_alike, mut groups) = (Vec::new(), Vec::new());
        // A row met is answered by the key it was given, which it then holds no more.
        let rekeyed = meets.as_ref().is_some_and(|Meets { key, said, .. }| {
            let said = said.as_ref();
            said.is_some_and(|said| key.iter().any(|column| said.gives(*column)))
        });
        let mut rows = Vec::with_capacity(self.rows.len());
        for (place, mut given) in self.rows.into_iter().enumerate() {
            given.over(&self.said);
            let filled = || {
                let (alike, row) = fresh.row::<E>(given)?;
                if alike == of_alike.len() {
                    let alike = &fresh.alike[alike];
                    of_alike.push(grouped(
                        scope,
                        entity,
                        &mut groups,
                        &row,
                        alike,
                        meets.as_ref(),
                    )?);
                }
                Ok((of_alike[alike], row))
            };
            let (group, row) = filled().map_err(|met: RepoError| met.of_row(place))?;
            let key = meets.as_ref().map(|meets| row.meets(entity, &meets.key));
            // No list holds an array for each row, and a document is kept in words of its own.
            let unlisted = |value: &Value| matches!(value, Value::List(..) | Value::Json(_));
            let listed = match &key {
                Some(Some(key)) => !rekeyed && !key.iter().any(unlisted),
                Some(None) => false,
                None => true,
            };
            rows.push(Fresh {
                place,
                group,
                alone: !listed || !row.is_plain(),
                key: key.flatten(),
                row,
            });
        }
        let mut again = Vec::new();
        if let Some(Meets { key, once, .. }) = &meets {
            (rows, again) = by_key(rows);
            let twice = again.iter().min_by_key(|fresh| fresh.place);
            if let Some(other) = twice.filter(|_| *once) {
                let one = rows.iter().find(|one| one.key() == other.key());
                let one = one.map_or(other.place, |one| one.place);
                return Err(entity.given_twice(key, (one, other.place)).into());
            }
        }
        let mut pieces = pieces(entity, rows);
        pieces.extend(self::pieces(entity, again));
        Ok(Filled {
            scope,
            now: fresh.now,
            meets,
            groups,
            pieces,
            of: PhantomData,
        })
    }

    /// The statements it sends where each row is written, from the unit running here, for a test to
    /// read.
    #[doc(hidden)]
    pub fn statements(self) -> Result<Vec<Statement>, RepoError> {
        self.sending(None)
    }

    /// The same where a row meets a live one as `meets` says, whose read follows the insert.
    pub(crate) fn sending(self, meets: Option<Meets>) -> Result<Vec<Statement>, RepoError> {
        let filled = self.filled(meets)?;
        let mut sent = Vec::new();
        for piece in &filled.pieces {
            sent.push(filled.statement(piece));
            if piece.len() > 1 {
                sent.extend(filled.read(piece.iter()));
            }
        }
        Ok(sent)
    }

    async fn run(self) -> Result<Vec<E>, RepoError> {
        let rows = self.meeting(None).await?;
        Ok(rows.into_iter().map(|(row, _)| row).collect())
    }

    /// Each row, in the order given, and whether it was inserted: one it did not is what it met.
    pub(crate) async fn meeting(self, meets: Option<Meets>) -> Result<Vec<(E, bool)>, RepoError> {
        let (write, mut filled) = (RepoWrite::begin().await?, self.filled(meets)?);
        let pieces = mem::take(&mut filled.pieces);
        if pieces.is_empty() {
            return write.ended(Ok(Vec::new()));
        }
        write
            .run(async |lease: &mut Lease| filled.sent(lease, pieces).await)
            .await
    }
}

impl<E: Entity, W> Filled<E, W> {
    /// The one inserting `piece`, or what each of its rows does to the one it meets.
    fn statement(&self, piece: &[Fresh]) -> Statement {
        let (entity, group) = (E::info(), &self.groups[piece[0].group]);
        let allowed = group.allowed.clone();
        let updates = group.met.clone().zip(group.updates.clone());
        let updates = updates.map(|(met, mut changes)| {
            changes.stamp(entity, entity.updated_at, self.now);
            (met, changes)
        });
        let met = self.meets.as_ref().map(|meets| (&meets.key[..], updates));
        if let [Fresh { row, .. }] = piece {
            let row = row.clone();
            return match met {
                None => Statement::insert(entity, allowed, row),
                Some((key, None)) => Statement::insert_unless_met(entity, allowed, row, key),
                Some((key, Some((met, changes)))) => {
                    Statement::insert_or_update(entity, allowed, row, key, met, changes)
                }
            };
        }
        let rows: Vec<&Changeset> = piece.iter().map(|fresh| &fresh.row).collect();
        match met {
            None => Statement::insert_many(entity, allowed, &rows),
            Some((key, None)) => Statement::insert_many_unless_met(entity, allowed, &rows, key),
            Some((key, Some((met, changes)))) => {
                Statement::insert_many_or_update(entity, allowed, &rows, key, met, changes)
            }
        }
    }

    /// The one reading the rows that `piece` meets, where they stand as they are.
    fn read<'f>(&self, piece: impl Iterator<Item = &'f Fresh>) -> Option<Statement> {
        let mut piece = piece.peekable();
        let group = &self.groups[piece.peek()?.group];
        let (meets, reached) = (self.meets.as_ref()?, group.met.as_ref()?);
        if group.updates.is_some() {
            return None;
        }
        let keys: Option<Vec<&[Value]>> = piece.map(|fresh| fresh.key.as_deref()).collect();
        Some(Statement::rows_met(E::info(), reached, &meets.key, &keys?))
    }

    /// Each row of `pieces` and whether it was inserted, in the order given. Those a statement leaves
    /// out are sent again, cut in two, so that one alone is told why as an insert of one is.
    async fn sent(
        &self,
        lease: &mut Lease,
        mut pieces: Vec<Vec<Fresh>>,
    ) -> Result<Vec<(E, bool)>, RepoError> {
        let count = pieces.iter().map(Vec::len).sum();
        let mut answers: Vec<_> = iter::repeat_with(|| None).take(count).collect();
        pieces.reverse();
        while let Some(piece) = pieces.pop() {
            match &piece[..] {
                [] => continue,
                [alone] => {
                    let one = self.one(lease, alone).await;
                    answers[alone.place] = Some(one.map_err(|met| met.of_row(alone.place))?);
                    continue;
                }
                _ => {}
            }
            let (answered, mut left) = (self.many(lease, &piece).await?, Vec::new());
            for (fresh, answer) in piece.into_iter().zip(answered) {
                match answer {
                    Some(answer) => answers[fresh.place] = Some(answer),
                    None => left.push(fresh),
                }
            }
            let later = left.split_off(left.len().div_ceil(2));
            pieces.extend([later, left]);
        }
        whole(answers)
    }

    /// `fresh`, as an insert of it alone does.
    async fn one(&self, lease: &mut Lease, fresh: &Fresh) -> Result<(E, bool), RepoError> {
        let (group, row) = (&self.groups[fresh.group], fresh.row.clone());
        let insert = RepoInsert::<E, W>::filled(self.scope, row.clone());
        let statement = || self.statement(slice::from_ref(fresh));
        let (Some(Meets { key, said, .. }), Some(reached)) = (&self.meets, &group.met) else {
            return Ok((insert.sent(lease, statement()).await?, true));
        };
        if group.updates.is_some() {
            let upsert = RepoInsertOrUpdate::saying(insert, key.clone(), said.clone());
            return Ok(match upsert.sent(lease, statement()).await? {
                Upsertion::New(row) => (row, true),
                Upsertion::Updated(row) => (row, false),
            });
        }
        let met = Meeting {
            allowed: group.allowed.clone(),
            held: Criteria::holding(&row, key),
            row,
            reached: reached.clone(),
        };
        Ok(match insert.sent_or_read(lease, met, key).await? {
            Insertion::New(row) => (row, true),
            Insertion::Existing(row) => (row, false),
        })
    }

    /// Each row of `piece` that one statement writes, or that it meets, and whether it was inserted.
    async fn many(
        &self,
        lease: &mut Lease,
        piece: &[Fresh],
    ) -> Result<Vec<Option<(E, bool)>>, RepoError> {
        let entity = E::info();
        let (key, updates) = match &self.meets {
            Some(meets) => (&meets.key[..], self.groups[piece[0].group].updates.as_ref()),
            None => (&[][..], None),
        };
        let places: Vec<usize> = key.iter().map(|name| entity.place(*name)).collect();
        let mut next = 0;
        let read = |row: &mut RowReader<'_>| {
            let held = |fresh: &Fresh| {
                let held = places.iter().filter_map(|place| row.held(*place));
                let key = fresh.key.as_deref().unwrap_or_default();
                Key(key).against(held)
            };
            // The server most often answers them as they are sent: in the order of their keys.
            let met = || match piece.get(next).is_some_and(|fresh| held(fresh).is_eq()) {
                true => Some(next),
                false => piece.binary_search_by(held).ok(),
            };
            let met = (!places.is_empty()).then(met).flatten();
            next = met.map_or(next, |met| met + 1);
            let read = E::read(row)?;
            let at = match places.is_empty() {
                true => usize::try_from(row.read::<i64>()?).ok(),
                false => met,
            };
            Ok::<_, EngineError>(Wrote {
                row: read,
                at,
                new: updates.is_none() || row.read()?,
                kept: row.is_kept()?,
            })
        };
        let wrote = lease.answered(self.statement(piece), read).await;
        let mut answers: Vec<_> = piece.iter().map(|_| None).collect();
        // The first of those their caller may not leave so, one at no place told being the last.
        let mut refused: Option<(usize, bool)> = None;
        let mut otherwise = false;
        for wrote in wrote.map_err(|met| entity.stored_twice(key, met))? {
            let at = wrote.at.unwrap_or(piece.len());
            if !wrote.kept && refused.is_none_or(|(first, _)| at < first) {
                refused = Some((at, wrote.new));
            }
            match answers.get_mut(at) {
                Some(answer) => *answer = Some((wrote.row, wrote.new)),
                None if self.meets.is_some() => otherwise = true,
                None => return Err(misplaced()),
            }
        }
        let left: Vec<usize> = (0..piece.len())
            .filter(|at| answers[*at].is_none())
            .collect();
        let first = left.first().filter(|_| left.len() < piece.len());
        // Its keys are asked for once for all of them, so a trigger alone keeps some of them out: sent
        // again, one might be let in.
        if let (None, Some(&out)) = (&self.meets, first)
            && refused.is_none_or(|(at, _)| out < at)
        {
            let mut alone = self.statement(slice::from_ref(&piece[out]));
            let keyed = !alone.take_references().is_empty();
            let refused = RepoInsert::<E, W>::kept_out(lease, keyed);
            return Err(refused.of_row(piece[out].place));
        }
        if let Some((at, new)) = refused {
            let fresh = piece.get(at);
            let refused = match updates.filter(|_| !new) {
                Some(changes) => {
                    let scope = self.scope.by(Action::Update);
                    scope.outside(entity, &changes.columns())
                }
                None => {
                    let chosen = fresh.unwrap_or(&piece[0]).row.chosen(entity);
                    self.scope.outside(entity, &chosen)
                }
            };
            return Err(match fresh {
                Some(fresh) => refused.of_row(fresh.place),
                None => refused,
            });
        }
        if otherwise {
            return Err(entity.kept_otherwise(key).into());
        }
        if let Some(met) = self.read(left.iter().map(|at| &piece[*at])) {
            let read = |row: &mut RowReader<'_>| Ok((E::read(row)?, row.read::<i64>()?));
            for (row, at) in lease.answered(met, read).await? {
                answers[nth(&left, at)?] = Some((row, false));
            }
        }
        Ok(answers)
    }
}

/// That the server answered a row, and no place a call has.
fn misplaced() -> RepoError {
    RepoError::other("the server answers a row at no place of the call: nothing it wrote is kept")
}

/// The one of `places` that the server says is at `at`.
fn nth(places: &[usize], at: i64) -> Result<usize, RepoError> {
    let place = usize::try_from(at).ok().and_then(|at| places.get(at));
    place.copied().ok_or_else(misplaced)
}

/// What is answered of each row, each being answered.
fn whole<T>(answers: Vec<Option<T>>) -> Result<Vec<T>, RepoError> {
    let answers = answers.into_iter().collect::<Option<_>>();
    answers.ok_or_else(misplaced)
}

/// The place among `groups` of the one that `row` goes with, `alike` being what those saying the same
/// columns share.
fn grouped(
    scope: RepoScope,
    entity: &'static EntityInfo,
    groups: &mut Vec<Group>,
    row: &Changeset,
    alike: &Alike,
    meets: Option<&Meets>,
) -> Result<usize, RepoError> {
    let columns = row.columns();
    let updates = meets.filter(|meets| meets.action == Action::Update);
    let same = |group: &Group| {
        let same = group.columns.len() == columns.len()
            && columns.iter().all(|column| group.columns.contains(column));
        // What a row met becomes is read off what its caller chose.
        let same = same && (updates.is_none() || group.chosen == alike.chosen);
        same && group.allowed.leaves_as(&alike.allowed)
    };
    if let Some(place) = groups.iter().position(same) {
        return Ok(place);
    }
    let updates = updates.map(|Meets { key, said, .. }| {
        let brought = || brought(entity, key, &alike.chosen);
        said.clone().unwrap_or_else(brought)
    });
    let updates = updates.filter(|changes| !changes.is_empty());
    let met = meets.map(|Meets { key, action, .. }| {
        let held = Criteria::holding(row, key);
        match &updates {
            Some(changes) => updating(scope, entity, changes, &held),
            None => scope.by(*action).filter(entity, [&held]),
        }
    });
    groups.push(Group {
        columns,
        chosen: alike.chosen.clone(),
        allowed: alike.allowed.clone(),
        met: met.transpose()?,
        updates,
    });
    Ok(groups.len() - 1)
}

/// `rows` in the order of their keys, which two calls wait for each other by, and apart those whose key
/// one before them gives. One that has none comes first.
fn by_key(mut rows: Vec<Fresh>) -> (Vec<Fresh>, Vec<Fresh>) {
    rows.sort_by(|one, other| one.key().cmp(&other.key()));
    let again = |pair: &[Fresh]| pair[0].key.is_some() && pair[0].key() == pair[1].key();
    let again: Vec<bool> = rows.windows(2).map(again).collect();
    let mut again = iter::once(false).chain(again);
    let again = rows.extract_if(.., |_| again.next().unwrap_or_default());
    let again = again.collect();
    (rows, again)
}

/// `rows` as statements hold them, each of one group, in the order of the first of each.
fn pieces(entity: &'static EntityInfo, rows: Vec<Fresh>) -> Vec<Vec<Fresh>> {
    let (apart, mut pieces) = (apart(entity, &rows), Vec::<Vec<Fresh>>::new());
    let mut open = 0;
    for (row, apart) in rows.into_iter().zip(apart) {
        if apart {
            open = pieces.len();
        }
        let alike = |piece: &&mut Vec<Fresh>| piece[0].group == row.group;
        match pieces[open..].iter_mut().rfind(alike) {
            Some(piece) if piece.len() < MOST => piece.push(row),
            _ => pieces.push(vec![row]),
        }
    }
    pieces
}

/// Whether each of `rows` goes in no statement of one before it: where one of the two goes alone, or
/// points to the other. A key is asked for as its statement starts, and the server looks at it as it
/// ends: a row would miss the one it points to before it, and find one after it.
fn apart(entity: &'static EntityInfo, rows: &[Fresh]) -> Vec<bool> {
    let own = pointing_within(entity);
    // The keys that rows since the last one apart give, and those they are found by.
    let (mut given, mut found) = (HashSet::new(), HashSet::new());
    let mut was_alone = false;
    let mut each = Vec::with_capacity(rows.len());
    for Fresh { alone, row, .. } in rows {
        let held = |by, column| Some((by, Key(slice::from_ref(row.value(column)?))));
        let gives = |(by, (key, _)): (usize, &(ColumnName, ColumnName))| held(by, *key);
        let is_found = |(by, (_, to)): (usize, &(ColumnName, ColumnName))| held(by, *to);
        let gives: Vec<_> = own.iter().enumerate().filter_map(gives).collect();
        let is_found: Vec<_> = own.iter().enumerate().filter_map(is_found).collect();
        let points = gives.iter().any(|key| found.contains(key));
        let pointed = is_found.iter().any(|key| given.contains(key));
        let apart = *alone || was_alone || points || pointed;
        if apart {
            given.clear();
            found.clear();
        }
        given.extend(gives);
        found.extend(is_found);
        was_alone = *alone;
        each.push(apart);
    }
    each
}

impl<E: Entity, W: 'static> IntoFuture for RepoInsertMany<E, W> {
    type Output = Result<Vec<E>, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.run())
    }
}

#[cfg(test)]
mod tests {
    use super::{nth, whole};

    /// No server is known to: one that did would shift each row after it, or hand one for another.
    #[test]
    fn a_row_answered_at_no_place_is_refused() {
        assert_eq!(nth(&[4, 7], 1).ok(), Some(7));
        assert!(nth(&[4, 7], -1).is_err());
        assert!(nth(&[4, 7], 2).is_err());
        assert_eq!(whole(vec![Some(1), Some(2)]).ok(), Some(vec![1, 2]));
        assert!(whole(vec![Some(1), None]).is_err());
    }
}
