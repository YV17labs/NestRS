//! [`Making`] — one call of a factory.

use std::{iter, mem, slice};

use nest_rs_database::__private::{
    BelongsTo, Changeset, ColumnName, Criteria, Entity, IntoNewRow as _, NewRow, Relation,
    RelationInfo, RowFilter, RowReader, SqlType, Statement, UnitTurn, Value,
};

use super::factory::Factory;
use super::fake::Fake;
use super::given::Given;
use super::graph::{Graph, agrees_by, is_of_tenant};
use super::held::{Held, columns};
use super::parents::{Parents, Turns};
use super::row_seed::{Call, RowSeed};
use super::tenants::{same, tenant_of};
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
    /// What its rows point to others by.
    pub(super) pointed: Vec<Pointed>,
    /// What a row met again is to hold in the columns at these places, in a seeder: that of each row.
    pub(super) asked: Vec<Vec<(usize, Option<Value>)>>,
}

/// One relation the rows of a call point to others by.
pub(super) struct Pointed {
    relation: &'static RelationInfo,
    /// The keys they hold, in `turns`.
    keys: Vec<Value>,
    turns: Turns,
    /// Whether the call was told of the rows it points to, and did not make them unasked.
    told: bool,
    /// Whether they are those of an `.among`, any of which a row met again may point to: its tenant
    /// is one alone.
    among: bool,
}

impl Pointed {
    fn key(&self, place: usize) -> &Value {
        &self.keys[self.turns.at(place)]
    }
}

impl<E: Entity> Making<'_, E> {
    /// Find the row that `relation` points to, where its key is known and nothing was given: what
    /// `.set` says of it, or the tenant agreed on.
    pub async fn find<T: Entity>(
        &mut self,
        relation: Relation<E, BelongsTo<T>>,
    ) -> Result<(), RepoError> {
        let (entity, relation) = (E::info(), relation.info());
        let key = entity.columns[relation.key].name;
        let said = self.told.said.value(key);
        if said.is_none() && self.told.said.gives(key) {
            return Err(self.told.refused(format_args!(
                "is told of no `{}`: leave it out of #[factory], where a row may have none",
                relation.name
            )));
        }
        if self.told.gives(relation) {
            return Ok(());
        }
        let agreed = self.graph.tenants.of(entity);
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
        if !agrees_by::<E>(relation, &row, &mut self.graph.tenants) {
            return Err(self.told.points_elsewhere(relation));
        }
        self.told.give(relation, Given::Row(row));
        Ok(())
    }

    /// The same of the relations the attribute leaves out, which say whose the rows are too.
    pub async fn find_others(&mut self) -> Result<(), RepoError> {
        let said = self.told.said.clone();
        self.agree_by_key(slice::from_ref(&said)).await
    }

    /// That those `rows` point to by a key said by hand are of their tenant.
    async fn agree_by_key(&mut self, rows: &[Changeset]) -> Result<(), RepoError> {
        let entity = E::info();
        for relation in entity.relations {
            let target = (relation.target)();
            let mut pointed = self.pointed.iter();
            let given =
                self.told.gives(relation) || pointed.any(|by| by.relation.key == relation.key);
            let Some(tenant) = tenant_of(target).filter(|_| !given) else {
                continue;
            };
            let key = entity.columns[relation.key].name;
            let keys = rows.iter().filter_map(|row| row.value(key).cloned());
            let mut keys: Vec<Value> = keys.collect();
            keys.dedup_by(|one, other| same(Some(one), Some(other)));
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
                if !self.graph.tenants.agree(target, tenant.as_ref()) {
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
        let among = given.is_none().then(|| self.graph.among(T::info().id));
        let among = among.flatten();
        let chosen = among.is_some();
        let told = given.is_some() || chosen;
        let held = match (given, among) {
            (Some((_, given)), _) => self.had(given, count).await?,
            (None, Some(among)) => among,
            (None, None) => self.had(Given::by(new()), count).await?,
        };
        if held.columns.is_empty() && self.count > 0 {
            let why = format_args!("is to choose a `{}` among none", T::info().name);
            return Err(self.told.refused(why));
        }
        let of = if one { 1 } else { held.columns.len() };
        let mut turns = Turns::new(1, of);
        if chosen {
            turns = Turns::new(self.graph.turns.max(1), of);
            self.graph.turns = turns.all;
        }
        self.point(relation, &held, turns, told, chosen && !one)?;
        Ok(Parents::new(held.rows()?, turns))
    }

    /// The row that `given` is, or the `count` it makes.
    async fn had(&mut self, given: Given, count: usize) -> Result<Held, RepoError> {
        match given {
            Given::Row(row) => Ok(row),
            Given::Factory(factory) => factory.made(count, self.graph).await,
        }
    }

    /// That its rows point by `relation` to those of `held`, in `turns`.
    fn point(
        &mut self,
        relation: &'static RelationInfo,
        held: &Held,
        turns: Turns,
        told: bool,
        among: bool,
    ) -> Result<(), RepoError> {
        if !agrees_by::<E>(relation, held, &mut self.graph.tenants) {
            return Err(self.told.points_elsewhere(relation));
        }
        let found_by = relation.found_by().name;
        let keys = held.columns.iter().map(|row| row.value(found_by).cloned());
        let keys: Option<Vec<Value>> = keys.collect();
        let keys = keys.ok_or_else(|| relation.missing(E::info()))?;
        self.pointed.push(Pointed {
            relation,
            keys,
            turns,
            told,
            among,
        });
        Ok(())
    }

    /// Its rows, inserted: what `define` answers for each, then what the factory was told of all of
    /// them, then of that one.
    pub async fn insert(
        mut self,
        define: impl Fn(usize, &mut Fake) -> Changeset + Send,
    ) -> Result<Vec<E>, RepoError> {
        // Those by a relation the attribute leaves out.
        for (relation, given) in mem::take(&mut self.told.given) {
            let held = self.had(given, self.count.min(1)).await?;
            self.point(relation, &held, Turns::new(1, 1), true, false)?;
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
        let rows = RepoInsertManyOrExisting::by(rows, key.clone(), true).await?;
        self.met(rows, &key).await
    }

    /// `rows`, once each met again is what this call was told of it, no other call of its seeder makes
    /// it, and none inserted is there, deleted, which a `key` that is a unique index alone lets a live
    /// one stand beside.
    async fn met(
        &mut self,
        rows: Vec<Insertion<E>>,
        key: &[ColumnName],
    ) -> Result<Vec<E>, RepoError> {
        let entity = E::info();
        let own = entity.key.iter().map(|at| entity.columns[*at].name);
        let stands_beside = entity.deleted_at.is_some() && !own.eq(key.iter().copied());
        let among = |at: usize, held: Option<&Value>| {
            let mut lists = self.pointed.iter().filter(|by| by.among);
            let list = lists.find(|by| by.relation.key == at);
            list.is_some_and(|by| by.keys.iter().any(|key| same(Some(key), held)))
        };
        let (mut answered, mut inserted) = (Vec::with_capacity(rows.len()), Vec::new());
        for (place, (row, asked)) in rows.into_iter().zip(&self.asked).enumerate() {
            let new = matches!(row, Insertion::New(_));
            let row = row.row();
            let held = columns(&row);
            let holds = |at: &usize| held.value(entity.columns[*at].name).cloned();
            let mut asked = asked.iter();
            if let Some((at, _)) = asked.find(|(at, asked)| {
                let held = holds(at);
                !same(held.as_ref(), asked.as_ref()) && !among(*at, held.as_ref())
            }) {
                return Err(self.told.refused(format_args!(
                    "meets a row made before, of another `{}` than it is told, or it was changed \
                     since: put a new call after those there, or start again from an empty database \
                     by `migrate fresh`",
                    entity.columns[*at].field
                )));
            }
            let id = entity.key.iter().filter_map(holds).collect();
            if !self.call.answers(entity.id, place, id) {
                return Err(self.told.refused(format_args!(
                    "makes one row in two calls of its seeder: say another {} in each, or make it \
                     once and give it",
                    entity.fields(key)
                )));
            }
            let key = key.iter().filter_map(|column| held.value(*column).cloned());
            let key: Vec<Value> = key.collect();
            // No list holds an array for each row, nor a document.
            let unlisted = |value: &Value| matches!(value, Value::List(..) | Value::Json(_));
            if new && stands_beside && !key.iter().any(unlisted) {
                inserted.push(key);
            }
            answered.push(row);
        }
        if !inserted.is_empty() {
            let inserted: Vec<&[Value]> = inserted.iter().map(Vec::as_slice).collect();
            let deleted = RowFilter::unscoped().deleted_alone();
            let deleted = Statement::rows_met(entity, &deleted, key, &inserted);
            let mut turn = UnitTurn::to_read().await?;
            let deleted = turn.lease().await?.answered(deleted, |_| Ok(()));
            if !deleted.await?.is_empty() {
                return Err(entity.held_deleted(key).into());
            }
        }
        Ok(answered)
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
        for by in &self.pointed {
            let key = entity.columns[by.relation.key].name;
            if row.value(key).is_none() {
                row.fill(key, by.key(place).clone());
            }
        }
        let tenant = tenant_of(entity).map(|place| entity.columns[place].name);
        if let (Some(tenant), Some(agreed)) = (tenant, self.graph.tenants.of(entity))
            && !row.gives(tenant)
        {
            row.fill(tenant, agreed.clone());
        }
        row.over(&self.told.said);
        let before = self.call.runs_again().then(|| row.clone());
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
        if let Some(before) = before {
            let asked = (0..entity.columns.len()).filter(|at| self.asks(*at, &before, &row));
            let asked = asked.map(|at| (at, row.value(entity.columns[at].name).cloned()));
            self.asked.push(asked.collect());
        }
        Ok(row)
    }

    /// Whether a row met again is to hold what `row` does in the column at `place`: whose it is, and,
    /// where the call was told so, whom it points to and what no other row holds. `before` is what it
    /// was until an `.each` spoke.
    fn asks(&self, place: usize, before: &Changeset, row: &Changeset) -> bool {
        let (entity, name) = (E::info(), E::info().columns[place].name);
        let mut unique = entity.indexes.iter().filter(|index| index.unique);
        let points = entity.relations.iter().any(|by| by.key == place);
        let given = |by: &Pointed| by.told && by.relation.key == place;
        let told = self.told.said.gives(name)
            || self.pointed.iter().any(given)
            || !same(before.value(name), row.value(name));
        let kept = points || unique.any(|index| index.columns.contains(&place));
        tenant_of(entity) == Some(place) || (told && kept)
    }

    /// That the row at `place` points to those it was made with, and is of their tenant: a definition
    /// and an `.each` say what they like.
    fn agree(&mut self, row: &Changeset, place: usize) -> Result<(), RepoError> {
        let entity = E::info();
        for by in &self.pointed {
            let key = &entity.columns[by.relation.key];
            let said = row.value(key.name);
            if said.is_some() && !same(said, Some(by.key(place))) {
                let (factory, entity, by) = (self.told.factory, entity.name, by.relation.name);
                let key = key.field;
                return Err(RepoError::other(format!(
                    "`{factory}`: a row says another `{key}` than the parent it is made with: give \
                     the parent, `.set({entity}::{by}, …)` or `.among(…)`"
                )));
            }
        }
        let Some(tenant) = tenant_of(entity) else {
            return Ok(());
        };
        let (name, column) = (entity.name, &entity.columns[tenant]);
        let (field, said) = (column.field, row.value(column.name));
        // The first says it for all, and one of none is where nothing says otherwise.
        if place == 0 {
            self.graph.tenants.agree(entity, said);
        }
        let alike = same(said, self.graph.tenants.of(entity));
        if !row.gives(column.name) {
            return Err(self.told.refused(format_args!(
                "cannot say the `{field}` of its rows: write `.set({name}::{field}, …)`, or give it a \
                 parent that has one"
            )));
        }
        if !alike {
            let why = format_args!("a row says another `{field}`");
            return Err(self.told.of_two(why));
        }
        Ok(())
    }
}
