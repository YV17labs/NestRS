//! [`Told`] — what a factory was told of its rows.

use nest_rs_database::__private::{Changeset, Entity, NewRow};

use super::making::Making;
use super::row_seed::{Call, MOST};
use crate::error::RepoError;

/// What one row alone says, by its place.
pub(super) type Each<E> = Box<dyn FnMut(NewRow<E, ()>, usize) -> NewRow<E, ()> + Send>;

/// What a factory of `E` was told of its rows: all that one holds.
pub struct Told<E> {
    pub(super) factory: &'static str,
    /// What `.set` says of every row.
    pub(super) said: Changeset,
    pub(super) each: Vec<Each<E>>,
}

impl<E> Told<E> {
    /// Nothing yet, of the factory whose type is named so.
    pub fn new(factory: &'static str) -> Self {
        Self {
            factory,
            said: Changeset::default(),
            each: Vec::new(),
        }
    }

    /// That `change` says of each row what it alone holds.
    pub fn each(
        &mut self,
        change: impl FnMut(NewRow<E, ()>, usize) -> NewRow<E, ()> + Send + 'static,
    ) {
        self.each.push(Box::new(change));
    }

    pub(super) fn refused(&self, why: &str) -> RepoError {
        RepoError::other(format!("`{}` {why}", self.factory))
    }
}

impl<E: Entity> Told<E> {
    /// Start a call that makes `count` rows.
    pub fn begin(self, count: usize) -> Result<Making<E>, RepoError> {
        if count > MOST {
            return Err(self.refused("makes a million rows a call at most"));
        }
        Ok(Making::new(self, count, Call::on(&E::info().table)))
    }
}
