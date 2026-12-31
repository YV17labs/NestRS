//! [`RepoSync`] — the links of a row, made those it is given.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::pin::Pin;
use std::slice;

use nest_rs_authz::Action;
use nest_rs_database::__private::{
    Changeset, Criteria, EngineError, Entity, Key, Lease, LinksOf, ReadAs, RowReader, Value,
    Writable,
};
use nest_rs_database::atomic;
use nest_rs_orm_macros::expression;

use crate::error::RepoError;
use crate::insertion::Insertion;
use crate::repo_delete_many::RepoDeleteMany;
use crate::repo_deletion::RepoDeletion;
use crate::repo_insert_many_or_existing::RepoInsertManyOrExisting;
use crate::repo_scope::RepoScope;
use crate::repo_select::RepoSelect;
use crate::repo_update::{RepoUpdate, Set};
use crate::repo_write::{LOST, RepoWrite, unfound};
use crate::synced::Synced;

/// The links of a row, made those it is given, as [`Repo::sync`](crate::repo::Repo::sync) says.
#[must_use = "nothing is written until it is awaited"]
pub struct RepoSync<E, L> {
    scope: RepoScope,
    links: LinksOf,
    given: Vec<Changeset>,
    of: PhantomData<fn() -> (E, L)>,
}

impl<E: Writable, L: Writable> RepoSync<E, L> {
    pub(crate) fn new(scope: RepoScope, links: LinksOf, given: Vec<Changeset>) -> Self {
        Self {
            scope,
            links,
            given,
            of: PhantomData,
        }
    }

    async fn run(self) -> Result<Synced<L>, RepoError> {
        let (entity, to) = (L::info(), self.links.to());
        self.sendable()?;
        // Held first: two at once would each leave what the other makes.
        self.hold().await?;
        // The first of two to one row is the one, as `attach` has it.
        let keys: Vec<Value> = self
            .given
            .iter()
            .filter_map(|given| given.value(to).cloned())
            .collect();
        let mut new: HashMap<Key<'_>, usize> = HashMap::with_capacity(keys.len());
        for (at, key) in keys.iter().enumerate() {
            new.entry(Key(slice::from_ref(key))).or_insert(at);
        }
        let mut synced = Synced {
            attached: Vec::new(),
            updated: Vec::new(),
            detached: Vec::new(),
        };
        let (mut gone, mut changed) = (Vec::new(), Vec::new());
        let stand = self.stood(self.links.standing(keys.clone())).await?;
        let (held, stand): (Vec<Vec<Value>>, Vec<L>) = stand.into_iter().unzip();
        // What its caller may not read is written whatever it holds, or its refusal would tell.
        let said = entity.columns.iter().map(|column| column.name);
        let said = said.filter(|name| self.given.iter().any(|given| given.gives(*name)));
        let withheld = self.scope.withheld(entity, &said.collect::<Vec<_>>())?;
        for (held, link) in held.iter().zip(stand) {
            let one = &held[entity.place(to)];
            match new.remove(&Key(slice::from_ref(one))) {
                Some(at) => changed.push((at, self.said(at).changing(entity, held, &withheld))),
                None => {
                    gone.push(one.clone());
                    synced.detached.push(link);
                }
            }
        }
        self.erase(gone).await?;
        changed.retain(|(_, changes)| !changes.is_empty());
        changed.sort_unstable_by_key(|(at, _)| *at);
        for (at, changes) in changed {
            synced
                .updated
                .push(self.change(at, &keys[at], changes).await?);
        }
        let mut new: Vec<usize> = new.into_values().collect();
        new.sort_unstable();
        let rows = new.iter().map(|at| self.given[*at].clone()).collect();
        let create = self.scope.by(Action::Create);
        let made = RepoInsertManyOrExisting::<L>::of(create, &self.links, rows).await;
        let made = made.map_err(|met| met.of_row_among(&new))?;
        for (at, made) in new.into_iter().zip(made) {
            match made {
                Insertion::New(link) => synced.attached.push(link),
                // Another session linked it since they were read.
                Insertion::Existing(_) => {
                    let stood = self.stood(self.links.found(vec![keys[at].clone()]));
                    let Some((held, _)) = stood.await?.pop() else {
                        // And another erased it.
                        let lost = async |lease: &mut Lease| Err(lease.lost(LOST).into());
                        return RepoWrite::begin().await?.run(lost).await;
                    };
                    let changes = self.said(at).changing(entity, &held, &withheld);
                    if !changes.is_empty() {
                        let changed = self.change(at, &keys[at], changes);
                        synced.updated.push(changed.await?);
                    }
                }
            }
        }
        Ok(synced)
    }

    /// Refuse, before anything is sent, what no link is written with.
    fn sendable(&self) -> Result<(), RepoError> {
        self.links.writable()?;
        for (at, given) in self.given.iter().enumerate() {
            if let Some(why) = given.refused(L::info()) {
                return Err(RepoError::from(why).of_row(at));
            }
        }
        Ok(())
    }

    /// Those of its links that are `found`, each with what it holds, and held.
    async fn stood(&self, found: Criteria) -> Result<Vec<(Vec<Value>, L)>, RepoError> {
        let read = ReadAs::new(standing::<L>);
        let stood = RepoSelect::<L>::of_criteria(self.scope.by(Action::Read), found, read);
        stood.for_update().all().await
    }

    /// Hold the row whose links they are, where its caller may read it.
    async fn hold(&self) -> Result<(), RepoError> {
        let (reads, asked) = (self.scope.by(Action::Read), self.links.row());
        let mut row = asked.clone();
        // It reads the links as they stood before it waited for the row.
        let before = expression!(
            "pg_catalog.current_setting('transaction_isolation') \
             OPERATOR(pg_catalog.=) 'repeatable read'" as bool
        );
        let read = row.select::<E, _>(before);
        let row = RepoSelect::<E>::of_criteria(reads, row, read).for_update();
        match row.one().await? {
            Some(true) => return Err(self.links.read_before().into()),
            Some(false) => return Ok(()),
            None => {}
        }
        if let RepoScope::Everyone = self.scope {
            return Err(self.links.missing().map_or(RepoError::NotFound, Into::into));
        }
        let told = async |lease: &mut Lease| Err(unfound(lease, reads, E::info(), asked).await);
        match RepoWrite::begin().await?.run::<()>(told).await {
            Err(RepoError::NotFound) => Err(RepoError::UnknownReference {
                columns: vec![self.links.key()[0].to_string()],
                row: None,
            }),
            met => met,
        }
    }

    /// What the link given at `at` says beside what tells it from another.
    fn said(&self, at: usize) -> Changeset {
        self.given[at].clone().without(&self.links.key())
    }

    /// Erase the links to `gone`, each of which stands.
    async fn erase(&self, gone: Vec<Value>) -> Result<(), RepoError> {
        if gone.is_empty() {
            return Ok(());
        }
        let (scope, count) = (self.scope.by(Action::Delete), gone.len() as u64);
        let found = self.links.found(gone);
        let erase = RepoDeleteMany::<L>::of(scope, RepoDeletion::EraseLive, &self.links, found);
        if erase.await? < count {
            scope.unreached(L::info(), None);
            return Err(RepoError::forbidden(Vec::new()));
        }
        Ok(())
    }

    /// The link to `to`, which stands, once it says the `changes` of the one given at `at`.
    async fn change(&self, at: usize, to: &Value, changes: Changeset) -> Result<L, RepoError> {
        let asked = self.links.found(vec![to.clone()]);
        let update = RepoUpdate::<L, Set>::of(self.scope.by(Action::Update), asked, changes);
        let refused = |met| match met {
            RepoError::NotFound => RepoError::forbidden(Vec::new()),
            met => met,
        };
        update.await.map_err(|met| refused(met).of_row(at))
    }
}

/// What a link holds, column by column, and itself.
fn standing<L: Entity>(row: &mut RowReader<'_>) -> Result<(Vec<Value>, L), EngineError> {
    let held = (0..L::info().columns.len()).filter_map(|place| row.held(place).cloned());
    Ok((held.collect(), L::read(row)?))
}

impl<E: Writable, L: Writable> IntoFuture for RepoSync<E, L> {
    type Output = Result<Synced<L>, RepoError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(atomic(self.run()))
    }
}
