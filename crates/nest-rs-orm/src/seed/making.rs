//! [`Making`] — one call of a factory.

use nest_rs_database::__private::{Changeset, Entity, IntoNewRow as _, NewRow, SqlType};

use super::fake::Fake;
use super::row_seed::{Call, RowSeed};
use super::told::Told;
use crate::error::RepoError;
use crate::repo::Repo;

/// One call of a factory, which makes `count` rows of `E`.
pub struct Making<E> {
    told: Told<E>,
    count: usize,
    call: Call,
}

impl<E: Entity> Making<E> {
    pub(super) fn new(told: Told<E>, count: usize, call: Call) -> Self {
        Self { told, count, call }
    }

    /// Its rows, inserted: what `define` answers for each, then what the factory was told of all of
    /// them, then of that one.
    pub async fn insert(
        mut self,
        define: impl Fn(usize, &mut Fake) -> Changeset + Send,
    ) -> Result<Vec<E>, RepoError> {
        let rows = (0..self.count).map(|place| {
            let seed = self.call.row(place);
            let row = define(place, &mut Fake::of(&seed));
            NewRow::of(self.filled(row, place, &seed))
        });
        let rows: Vec<NewRow<E, ()>> = rows.collect();
        Repo::<E>::unscoped().insert_many(rows).await
    }

    fn filled(&mut self, mut row: Changeset, place: usize, seed: &RowSeed) -> Changeset {
        let entity = E::info();
        row.over(&self.told.said);
        let changed = |row, change: &mut super::told::Each<E>| change(row, place);
        let row = self.told.each.iter_mut().fold(NewRow::of(row), changed);
        let mut row = row.given();
        if let [key] = entity.key {
            let key = &entity.columns[*key];
            if key.sql == SqlType::Uuid && !row.gives(key.name) {
                row.fill(key.name, seed.key());
            }
        }
        row
    }
}
