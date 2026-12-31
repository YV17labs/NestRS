//! [`Held`] — rows that others point to.

use std::any::Any;
use std::sync::Arc;

use nest_rs_database::__private::{Changeset, Entity, EntityInfo, Value};

use super::graph::tenant_of;
use crate::error::RepoError;

/// Rows of one entity that others point to, and what each holds in its columns.
#[derive(Clone)]
pub(super) struct Held {
    pub(super) entity: &'static EntityInfo,
    /// A `Vec` of them.
    rows: Arc<dyn Any + Send + Sync>,
    pub(super) columns: Arc<[Changeset]>,
}

/// What `row` holds in its columns.
pub(super) fn columns<T: Entity>(row: &T) -> Changeset {
    let mut columns = Changeset::default();
    row.write(&mut columns);
    columns
}

impl Held {
    pub(super) fn of<T: Entity>(rows: Vec<T>) -> Self {
        Self {
            entity: T::info(),
            columns: rows.iter().map(columns).collect(),
            rows: Arc::new(rows),
        }
    }

    /// The rows themselves.
    pub(super) fn rows<T: Entity>(self) -> Result<Arc<Vec<T>>, RepoError> {
        let rows = self.rows.downcast();
        rows.map_err(|_rows| RepoError::other(format!("no row of `{}`", T::info().name)))
    }

    /// Whose each of them is, where its entity says it.
    pub(super) fn tenants(&self) -> impl Iterator<Item = Option<&Value>> {
        let tenant = tenant_of(self.entity).map(|place| self.entity.columns[place].name);
        let each = self.columns.iter();
        each.map(move |row| tenant.and_then(|tenant| row.value(tenant)))
    }
}
