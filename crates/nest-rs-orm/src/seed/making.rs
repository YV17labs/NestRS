//! [`Making`] — one call of a factory.

use std::{iter, mem, slice};

use nest_rs_database::__private::{
    BelongsTo, Changeset, ColumnName, Criteria, Entity, IntoNewRow as _, NewRow, Relation,
    RelationInfo, RowFilter, RowReader, SqlType, Statement, UnitTurn, Value,
};

use super::factory::Factory;
use super::fake::Fake;
use super::given::Given;
use super::graph::{Graph, agrees, agrees_by, alike, is_of, is_of_tenant, tenant_of};
use super::held::{Held, columns};
use super::parents::Parents;
use super::row_seed::{Call, RowSeed};
use super::told::{Each, Told};
use crate::error::RepoError;
use crate::insertion::Insertion;
use crate::repo::Repo;
use crate::repo_insert_many_or_existing::RepoInsertManyOrExisting;
use crate::repo_scope::RepoScope;
use crate::repo_select::RepoSelect;

/// One call of a factory, which makes `count` rows of `E`.
pub struct Making<'g, E> {
    pub(super) told: Told<E>,
    pub(super) count: usize,
    pub(super) graph: &'g mut Graph,
    /// How many `.among` the calls that wait for this one said.
    pub(super) outside: usize,
    pub(super) call: Call,
    /// The keys its rows hold in turn, by the relations they point to others by.
    pub(super) pointed: Vec<(&'static RelationInfo, Vec<Value>)>,
}

impl<E: Entity> Making<'_, E> {
    /// Find the row that `relation` points to, where its key is known and nothing was given: what
    /// `.set` says of it, or the tenant agreed on.
    pub async fn find<T: Entity>(
        &mut self,
        relation: Relation<E, BelongsTo<T>>,
    ) -> Result<(), RepoError> {
        let (entity, relation) = (E::info(), relation.info());
        if self.told.gives(relation) {
            return Ok(());
        }
        let said = self.told.said.value(entity.columns[relation.key].name);
        let agreed = self.graph.tenant.as_ref();
        let Some(key) = said.or(agreed.filter(|_| is_of_tenant::<E>(relation))) else {
            return Ok(());
        };
        let found_by = relation.found_by().name;
        let mut held = Changeset::default();
        held.fill(found_by, key.clone());
        let mut select = RepoSelect::<T>::new(RepoScope::Everyone);
        select.rows.asked = Criteria::holding(&held, &[found_by]);
        let row = select.one().await?;
        let row = Held::of(vec![row.ok_or_else(|| relation.missing(entity))?]);
        if !agrees_by::<E>(relation, &row, &mut self.graph.tenant) {
            return Err(self.told.points_elsewhere(relation));
        }
        self.told.give(relation, Given::Row(row));
        Ok(())
    }

    /// The same of the relations the attribute leaves out, where nothing says yet whose the rows are.
    pub async fn find_others(&mut self) -> Result<(), RepoError> {
        if self.graph.tenant.is_some() {
            return Ok(());
        }
        let said = self.told.said.clone();
        self.agree_by_key(slice::from_ref(&said)).await
    }

    /// That those `rows` point to by a key said by hand are of their tenant.
    async fn agree_by_key(&mut self, rows: &[Changeset]) -> Result<(), RepoError> {
        let entity = E::info();
        for relation in entity.relations {
            let target = (relation.target)();
            let Some(tenant) = tenant_of(target) else {
                continue;
            };
            let mut pointed = self.pointed.iter().map(|(relation, _)| relation);
            if is_of_tenant::<E>(relation)
                || self.told.gives(relation)
                || pointed.any(|other| other.key == relation.key)
            {
                continue;
            }
            let key = entity.columns[relation.key].name;
            let keys = rows.iter().filter_map(|row| row.value(key).cloned());
            let mut keys: Vec<Value> = keys.collect();
            keys.dedup_by(|one, other| alike(one, other));
            if keys.is_empty() {
                continue;
            }
            // One that is not there is refused by the insert.
            let mut asked = Criteria::new();
            asked.one_of(relation.found_by(), keys);
            let asked = Statement::rows(target, RowFilter::unscoped(), asked);
            let mut turn = UnitTurn::to_read().await?;
            let tenant = |row: &mut RowReader<'_>| Ok(row.held(tenant).cloned());
            for tenant in turn.lease().await?.answered(asked, tenant).await? {
                let tenant = tenant.filter(|tenant| !matches!(tenant, Value::Null(_)));
                if !agrees(&mut self.graph.tenant, tenant.as_ref()) {
                    return Err(self.told.points_elsewhere(relation));
                }
            }
        }
        Ok(())
    }

    /// What its rows point to by `relation`: the row given or found, those of `.among`, or one that
    /// `new` makes for each.
    pub async fn parents<T: Entity, F: Factory<T>>(
        &mut self,
        relation: Relation<E, BelongsTo<T>>,
        new: fn() -> F,
    ) -> Result<Parents<T>, RepoError> {
        // Those before it may have said whose the rows are.
        self.find(relation.clone()).await?;
        let relation = relation.info();
        let given = &mut self.told.given;
        let given = given
            .extract_if(.., |(given, _)| given.key == relation.key)
            .next();
        let one = given.is_some() || is_of_tenant::<E>(relation);
        let count = if one { self.count.min(1) } else { self.count };
        let held = match given {
            Some((_, given)) => self.had(relation, given, count).await?,
            None => match self.graph.among(T::info().id) {
                Some(among) => among,
                None => self.had(relation, Given::by(new()), count).await?,
            },
        };
        let count = count.min(held.columns.len());
        if count == 0 && self.count > 0 {
            let why = format_args!("is to choose a `{}` among none", T::info().name);
            return Err(self.told.refused(why));
        }
        self.point(relation, &held, count)?;
        Ok(Parents::new(held.rows()?, count))
    }

    /// The row that `given` is, or the `count` it makes.
    async fn had(
        &mut self,
        relation: &'static RelationInfo,
        given: Given,
        count: usize,
    ) -> Result<Held, RepoError> {
        let factory = match given {
            Given::Row(row) => return Ok(row),
            Given::Factory(factory) => factory,
        };
        if !is_of_tenant::<E>(relation) {
            return factory.made(count, self.graph).await;
        }
        // Whose the tenants themselves are is another question.
        let agreed = self.graph.tenant.take();
        let made = factory.made(count, self.graph).await;
        self.graph.tenant = agreed;
        made
    }

    /// That its rows point by `relation` to the first `count` of `held`, in turn.
    fn point(
        &mut self,
        relation: &'static RelationInfo,
        held: &Held,
        count: usize,
    ) -> Result<(), RepoError> {
        if !agrees_by::<E>(relation, held, &mut self.graph.tenant) {
            return Err(self.told.points_elsewhere(relation));
        }
        let found_by = relation.found_by().name;
        let keys = held.columns.iter().take(count);
        let keys = keys.map(|row| row.value(found_by).cloned());
        let keys: Option<Vec<Value>> = keys.collect();
        let keys = keys.ok_or_else(|| relation.missing(E::info()))?;
        self.pointed.push((relation, keys));
        Ok(())
    }

    /// Its rows, inserted: what `define` answers for each, then what the factory was told of all of
    /// them, then of that one.
    pub async fn insert(
        mut self,
        define: impl Fn(usize, &mut Fake) -> Changeset + Send,
    ) -> Result<Vec<E>, RepoError> {
        // Those by a relation the attribute leaves out.
        let one = self.count.min(1);
        for (relation, given) in mem::take(&mut self.told.given) {
            let held = self.had(relation, given, one).await?;
            self.point(relation, &held, one)?;
        }
        let mut among = self.graph.among.drain(self.outside..);
        let unused = among.find(|(_, chosen)| !chosen && self.count > 0);
        drop(among);
        if let Some((unused, _)) = unused {
            return Err(self.told.refused(format_args!(
                "is to choose a `{}` among some, and no parent left to it is one",
                unused.entity.name
            )));
        }
        let mut rows = Vec::with_capacity(self.count);
        for place in 0..self.count {
            let seed = self.call.row(place);
            let row = define(place, &mut Fake::of(&seed));
            rows.push(self.filled(row, place, &seed)?);
        }
        self.agree_by_key(&rows).await?;
        let key = self.found_again_by(&rows)?;
        self.graph.depth -= 1;
        let rows = rows.into_iter().map(NewRow::<E, ()>::of);
        let rows = Repo::<E>::unscoped().insert_many(rows);
        let Some(key) = key else {
            return rows.await;
        };
        let rows = RepoInsertManyOrExisting::by(rows, key, true).await?;
        let rows: Vec<E> = rows.into_iter().map(Insertion::row).collect();
        let entity = E::info();
        if let Some(tenant) = tenant_of(entity).map(|place| entity.columns[place].name) {
            let mut held = rows.iter().map(columns);
            if !held.all(|row| is_of(&mut self.graph.tenant, row.value(tenant))) {
                let why = "one that a run before made is now of another";
                return Err(self.told.of_two(why));
            }
        }
        Ok(rows)
    }

    /// What a later run of the seeder that makes `rows` finds each of them again by: their key where
    /// each says it whole, else the first `unique` that each says with no null. None in a test, which
    /// makes them once.
    fn found_again_by(&self, rows: &[Changeset]) -> Result<Option<Vec<ColumnName>>, RepoError> {
        if !self.call.runs_again() {
            return Ok(None);
        }
        let entity = E::info();
        let named = |places: &[usize]| {
            let names = places.iter().map(|place| entity.columns[*place].name);
            names.collect::<Vec<_>>()
        };
        let unique = entity.indexes.iter().filter(|index| index.unique);
        let mut keys = iter::once(entity.key)
            .chain(unique.map(|index| index.columns))
            .map(named);
        let said = |key: &Vec<ColumnName>| {
            let mut each = rows.iter();
            each.all(|row| key.iter().all(|column| row.value(*column).is_some()))
        };
        let Some(key) = keys.find(said) else {
            let (factory, name) = (self.told.factory, entity.name);
            let key = entity.field(entity.key[0]);
            return Err(RepoError::other(format!(
                "a seeder runs again, and would write the rows of `{factory}` twice: the database \
                 counts `{key}`, and no unique column of `{name}` is said by each row"
            )));
        };
        Ok(Some(key))
    }

    /// `row`, as the definition answers it, and all else that is said of it.
    fn filled(
        &mut self,
        mut row: Changeset,
        place: usize,
        seed: &RowSeed,
    ) -> Result<Changeset, RepoError> {
        let entity = E::info();
        for (relation, keys) in &self.pointed {
            let key = entity.columns[relation.key].name;
            if row.value(key).is_none() {
                row.fill(key, keys[place % keys.len()].clone());
            }
        }
        let tenant = tenant_of(entity).map(|place| entity.columns[place].name);
        if let (Some(tenant), Some(agreed)) = (tenant, &self.graph.tenant)
            && !row.gives(tenant)
        {
            row.fill(tenant, agreed.clone());
        }
        row.over(&self.told.said);
        let changed = |row, change: &mut Each<E>| change(row, place);
        let row = self.told.each.iter_mut().fold(NewRow::of(row), changed);
        let mut row = row.given();
        if let [key] = entity.key {
            let key = &entity.columns[*key];
            if key.sql == SqlType::Uuid && !row.gives(key.name) {
                row.fill(key.name, seed.key());
            }
        }
        self.agree(&row, place)?;
        Ok(row)
    }

    /// That the row at `place` points to those it was made with, and is of their tenant: a definition
    /// and an `.each` say what they like.
    fn agree(&mut self, row: &Changeset, place: usize) -> Result<(), RepoError> {
        let entity = E::info();
        for (relation, keys) in &self.pointed {
            let key = entity.columns[relation.key].name;
            let said = row.value(key);
            if said.is_some_and(|said| !alike(said, &keys[place % keys.len()])) {
                let (factory, entity, by) = (self.told.factory, entity.name, relation.name);
                return Err(RepoError::other(format!(
                    "`{factory}`: a row says another `{key}` than the parent it is made with: give \
                     the parent, `.set({entity}::{by}, …)` or `.among(…)`"
                )));
            }
        }
        let Some(tenant) = tenant_of(entity) else {
            return Ok(());
        };
        let (name, column) = (entity.name, entity.columns[tenant].name);
        let said = row.value(column);
        let alike = is_of(&mut self.graph.tenant, said);
        if !row.gives(column) {
            return Err(self.told.refused(format_args!(
                "cannot say the `{column}` of its rows: write `.set({name}::{column}, …)`, or give it \
                 a parent that has one"
            )));
        }
        if !alike {
            let why = format_args!("a row says another `{column}`");
            return Err(self.told.of_two(why));
        }
        Ok(())
    }
}
