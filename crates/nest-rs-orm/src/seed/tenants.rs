//! [`Tenants`] — whose the rows that one call of a factory starts are.

use std::any::TypeId;
use std::slice;

use nest_rs_database::__private::{EntityInfo, Key, Value};

/// Whose the rows that one call of a factory starts are: one tenant of each kind, once a row or a call
/// says it. Two are of one kind that point to one entity, or, where either points to none, whose fields
/// have one name.
#[derive(Default)]
pub(super) struct Tenants(Vec<((Option<TypeId>, &'static str), Value)>);

/// Whether the database finds `one` equal to `other`, or neither says anything.
pub(super) fn same(one: Option<&Value>, other: Option<&Value>) -> bool {
    one.map(slice::from_ref).map(Key) == other.map(slice::from_ref).map(Key)
}

/// The place of the column of `entity` that says whose its rows are: none where each row is a tenant.
pub(super) fn tenant_of(entity: &EntityInfo) -> Option<usize> {
    entity.tenant.filter(|tenant| entity.key != [*tenant])
}

fn kind(entity: &EntityInfo) -> Option<(Option<TypeId>, &'static str)> {
    let tenant = tenant_of(entity)?;
    let mut relations = entity.relations.iter();
    let relation = relations.find(|relation| relation.key == tenant);
    let of = relation.map(|relation| (relation.target)().id);
    Some((of, entity.columns[tenant].field))
}

impl Tenants {
    /// The one that the rows of `entity` are of, where it is agreed on.
    pub(super) fn of(&self, entity: &EntityInfo) -> Option<&Value> {
        let (of, named) = kind(entity)?;
        let agreed = self.0.iter().find(|((other, field), _)| match (of, other) {
            (Some(of), Some(other)) => of == *other,
            _ => named == *field,
        });
        agreed.map(|(_, tenant)| tenant)
    }

    /// Whether `tenant`, which rows of `entity` are of, is the one agreed on, which it becomes where
    /// none is yet. None says nothing.
    pub(super) fn agree(&mut self, entity: &EntityInfo, tenant: Option<&Value>) -> bool {
        if self.of(entity).is_none() {
            self.0.extend(kind(entity).zip(tenant.cloned()));
        }
        tenant.is_none() || same(self.of(entity), tenant)
    }
}
