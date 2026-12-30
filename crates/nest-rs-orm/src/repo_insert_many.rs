//! [`RepoInsertMany`] — many rows to insert.

use std::collections::HashSet;
use std::marker::PhantomData;
use std::pin::Pin;
use std::slice;

use nest_rs_database::__private::{
    Changeset, ColumnName, EngineError, Entity, EntityInfo, Granted, IntoNewRow, Key, Lease,
    RowFilter, RowReader, Settable, Statement, pointing_within,
};

use crate::error::RepoError;
use crate::fresh_rows::FreshRows;
use crate::repo_insert::RepoInsert;
use crate::repo_scope::RepoScope;
use crate::repo_write::RepoWrite;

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

/// One row of the call, filled.
struct Fresh {
    /// Its place in the call.
    place: usize,
    /// The place of its [`Group`].
    group: usize,
    /// Whether it goes in a statement of its own.
    alone: bool,
    row: Changeset,
}

/// What the rows one statement may hold share.
struct Group {
    columns: Vec<ColumnName>,
    allowed: RowFilter,
}

impl<E: Entity, W> RepoInsertMany<E, W> {
    pub(crate) fn new<N: IntoNewRow<E, W>>(
        scope: RepoScope,
        rows: impl IntoIterator<Item = N>,
    ) -> Self {
        Self {
            scope,
            rows: rows.into_iter().map(IntoNewRow::given).collect(),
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

    /// The rows filled, and the groups they are of.
    fn filled(self) -> Result<(Vec<Fresh>, Vec<Group>), RepoError> {
        let mut fresh = FreshRows::of(self.scope, E::info());
        // The group of the rows that say the same columns, by their place in `fresh`.
        let (mut of_alike, mut groups) = (Vec::new(), Vec::new());
        let mut rows = Vec::with_capacity(self.rows.len());
        for (place, mut given) in self.rows.into_iter().enumerate() {
            given.over(&self.said);
            let filled = fresh.row::<E>(given);
            let (alike, row) = filled.map_err(|met| met.of_row(place))?;
            if alike == of_alike.len() {
                of_alike.push(grouped(&mut groups, &row, &fresh.alike[alike].allowed));
            }
            rows.push(Fresh {
                place,
                group: of_alike[alike],
                alone: !row.is_plain(),
                row,
            });
        }
        Ok((rows, groups))
    }

    /// The statements it sends where each row is written, from the unit running here, for a test to
    /// read.
    #[doc(hidden)]
    pub fn statements(self) -> Result<Vec<Statement>, RepoError> {
        let (rows, groups) = self.filled()?;
        let sent = |piece: Vec<Fresh>| {
            let allowed = groups[piece[0].group].allowed.clone();
            match &piece[..] {
                [alone] => Statement::insert(E::info(), allowed, alone.row.clone()),
                piece => Statement::insert_many(E::info(), allowed, &given(piece)),
            }
        };
        Ok(pieces(E::info(), rows).into_iter().map(sent).collect())
    }

    async fn run(self) -> Result<Vec<E>, RepoError> {
        let (write, scope) = (RepoWrite::begin().await?, self.scope);
        let (rows, groups) = self.filled()?;
        if rows.is_empty() {
            return write.ended(Ok(Vec::new()));
        }
        write
            .run(async |lease: &mut Lease| Self::sent(lease, scope, rows, &groups).await)
            .await
    }

    /// Each of `rows` as its table keeps it, in their order. Those a statement leaves out are sent
    /// again, cut in two, so that one alone is told why as an insert of one is.
    async fn sent(
        lease: &mut Lease,
        scope: RepoScope,
        rows: Vec<Fresh>,
        groups: &[Group],
    ) -> Result<Vec<E>, RepoError> {
        let entity = E::info();
        let mut answers = Vec::with_capacity(rows.len());
        let mut left = pieces(entity, rows);
        left.reverse();
        while let Some(mut piece) = left.pop() {
            let Some(first) = piece.first() else { continue };
            let allowed = groups[first.group].allowed.clone();
            if let [Fresh { place, row, .. }] = &piece[..] {
                let insert = Statement::insert(entity, allowed, row.clone());
                let one = RepoInsert::<E, W>::filled(scope, row.clone());
                let one = one.sent(lease, insert).await;
                answers.push((*place, one.map_err(|met| met.of_row(*place))?));
                continue;
            }
            let insert = Statement::insert_many(entity, allowed, &given(&piece));
            let mut wrote = vec![false; piece.len()];
            let mut refused = None;
            for (row, at, kept) in lease.answered(insert, placed::<E>).await? {
                wrote[at] = true;
                match kept {
                    true => answers.push((piece[at].place, row)),
                    false => refused = Some(refused.map_or(at, |first: usize| first.min(at))),
                }
            }
            if let Some(at) = refused {
                let Fresh { place, row, .. } = &piece[at];
                return Err(scope.outside(entity, &row.chosen(entity)).of_row(*place));
            }
            let mut wrote = wrote.into_iter();
            piece.retain(|_| !wrote.next().unwrap_or_default());
            let later = piece.split_off(piece.len().div_ceil(2));
            left.extend([later, piece]);
        }
        answers.sort_unstable_by_key(|(place, _)| *place);
        Ok(answers.into_iter().map(|(_, row)| row).collect())
    }
}

/// A row, its place among those its statement holds, and whether its caller may leave it so.
fn placed<E: Entity>(row: &mut RowReader<'_>) -> Result<(E, usize, bool), EngineError> {
    let (read, place) = (E::read(row)?, row.read::<i64>()?);
    let place = usize::try_from(place).unwrap_or_default();
    Ok((read, place, row.is_kept()?))
}

/// What each of `piece` gives.
fn given(piece: &[Fresh]) -> Vec<&Changeset> {
    piece.iter().map(|fresh| &fresh.row).collect()
}

/// The place among `groups` of the one `row` goes with, `allowed` being what its caller may leave.
fn grouped(groups: &mut Vec<Group>, row: &Changeset, allowed: &RowFilter) -> usize {
    let columns = row.columns();
    let alike = |group: &Group| {
        let same = group.columns.len() == columns.len()
            && columns.iter().all(|column| group.columns.contains(column));
        same && group.allowed.leaves_as(allowed)
    };
    groups.iter().position(alike).unwrap_or_else(|| {
        let allowed = allowed.clone();
        groups.push(Group { columns, allowed });
        groups.len() - 1
    })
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
