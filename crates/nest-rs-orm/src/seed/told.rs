//! [`Told`] — what a factory was told of its rows.

use nest_rs_database::__private::{Changeset, Entity, NewRow, RelationInfo, Value};

use super::given::Given;
use super::graph::{Graph, agrees, agrees_by, is_of_tenant, tenant_of};
use super::held::Held;
use super::making::Making;
use super::row_seed::{Call, MOST};
use crate::error::RepoError;

/// How many calls of a factory may wait for one another: more come back to the first.
const DEEPEST: usize = 32;

/// What one row alone says, by its place.
pub(super) type Each<E> = Box<dyn FnMut(NewRow<E, ()>, usize) -> NewRow<E, ()> + Send>;

/// What a factory of `E` was told of its rows: all that one holds.
pub struct Told<E> {
    pub(super) factory: &'static str,
    /// What `.set` says of every row.
    pub(super) said: Changeset,
    /// The rows they point to, by the relations that say so.
    pub(super) given: Vec<(&'static RelationInfo, Given)>,
    pub(super) each: Vec<Each<E>>,
    among: Vec<Held>,
}

impl<E> Told<E> {
    /// Nothing yet, of the factory whose type is named so.
    pub fn new(factory: &'static str) -> Self {
        Self {
            factory,
            said: Changeset::default(),
            given: Vec::new(),
            each: Vec::new(),
            among: Vec::new(),
        }
    }

    /// That `change` says of each row what it alone holds.
    pub fn each(
        &mut self,
        change: impl FnMut(NewRow<E, ()>, usize) -> NewRow<E, ()> + Send + 'static,
    ) {
        self.each.push(Box::new(change));
    }

    /// That every `T` a row points to, whichever it is made with, is one of `rows`.
    pub fn among<T: Entity + Clone>(&mut self, rows: &[T]) {
        self.among.retain(|held| held.entity.id != T::info().id);
        self.among.push(Held::of(rows.to_vec()));
    }

    /// That `relation` of every row points to `given`.
    pub(super) fn give(&mut self, relation: &'static RelationInfo, given: Given) {
        self.given.retain(|(other, _)| other.key != relation.key);
        self.given.push((relation, given));
    }

    pub(super) fn gives(&self, relation: &RelationInfo) -> bool {
        let mut given = self.given.iter();
        given.any(|(other, _)| other.key == relation.key)
    }

    pub(super) fn refused(&self, why: impl std::fmt::Display) -> RepoError {
        RepoError::other(format!("`{}` {why}", self.factory))
    }

    /// That `what` is of another tenant than the rest.
    pub(super) fn of_two(&self, what: impl std::fmt::Display) -> RepoError {
        self.refused(format_args!("makes rows of one tenant, and {what}"))
    }
}

impl<E: Entity> Told<E> {
    /// That `relation` points to a row of another tenant than the rest.
    pub(super) fn points_elsewhere(&self, relation: &RelationInfo) -> RepoError {
        let key = E::info().columns[relation.key].name;
        self.of_two(format_args!("`{key}` points to one of another"))
    }

    /// Whether what `.set` says of the tenant is what is `agreed`, which it becomes where nothing is
    /// yet. What else it was given is compared too, and refused where it is another's.
    pub(super) fn agree(&self, agreed: &mut Option<Value>) -> Result<bool, RepoError> {
        let entity = E::info();
        let tenant = tenant_of(entity);
        let said = tenant.and_then(|place| self.said.value(entity.columns[place].name));
        if !agrees(agreed, said) {
            return Ok(false);
        }
        for (relation, given) in &self.given {
            let alike = match given {
                Given::Row(row) => agrees_by::<E>(relation, row, agreed),
                // Whose the tenants themselves are is another question.
                Given::Factory(factory) if is_of_tenant::<E>(relation) => {
                    factory.agree(&mut None)?
                }
                Given::Factory(factory) => factory.agree(agreed)?,
            };
            if !alike {
                return Err(self.points_elsewhere(relation));
            }
        }
        for among in &self.among {
            let name = among.entity.name;
            if among.columns.is_empty() {
                return Err(self.refused(format_args!("is to choose a `{name}` among none")));
            }
            if !among.tenants().all(|tenant| agrees(agreed, tenant)) {
                return Err(self.of_two(format_args!("a `{name}` of `.among` is of another")));
            }
        }
        Ok(true)
    }

    /// Start a call that makes `count` rows, none being no call, once all it was told is found to
    /// agree.
    pub fn begin(
        mut self,
        count: usize,
        graph: &mut Graph,
    ) -> Result<Option<Making<'_, E>>, RepoError> {
        let call = Call::on(&E::info().table);
        if count == 0 {
            return Ok(None);
        }
        if count > MOST {
            return Err(self.refused("makes a million rows a call at most"));
        }
        if graph.depth == DEEPEST {
            return Err(self.refused(
                "makes its parents without end: leave out of #[factory] the one that comes back to it",
            ));
        }
        if !self.agree(&mut graph.tenant)? {
            return Err(self.of_two(format_args!("it is told to make them of another")));
        }
        let outside = graph.among.len();
        graph.among.append(&mut self.among);
        graph.depth += 1;
        Ok(Some(Making {
            told: self,
            count,
            graph,
            outside,
            call,
            pointed: Vec::new(),
        }))
    }
}
