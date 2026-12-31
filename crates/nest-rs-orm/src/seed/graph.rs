//! [`Graph`] — what the calls that one call of a factory starts share.

use std::any::TypeId;
use std::slice;

use nest_rs_database::__private::{Entity, EntityInfo, Key, RelationInfo, Value};

use super::held::Held;

/// What the calls that one call of a factory starts share, itself included.
#[derive(Default)]
pub struct Graph {
    /// The one all their rows are of, once a row or a call says it.
    pub(super) tenant: Option<Value>,
    /// The rows of each `.among`, the nearest call's last, and whether a call chose among them.
    pub(super) among: Vec<(Held, bool)>,
    /// How many of them wait for the one that runs.
    pub(super) depth: usize,
}

impl Graph {
    /// The rows of `entity` to choose among, where a call said some.
    pub(super) fn among(&mut self, entity: TypeId) -> Option<Held> {
        let mut nearest = self.among.iter_mut().rev();
        let (held, chosen) = nearest.find(|(held, _)| held.entity.id == entity)?;
        *chosen = true;
        Some(held.clone())
    }
}

/// Whether the database finds `one` equal to `other`.
pub(super) fn alike(one: &Value, other: &Value) -> bool {
    Key(slice::from_ref(one)) == Key(slice::from_ref(other))
}

/// Whether `tenant` is the one `agreed`, which it becomes where none is yet. None says nothing.
pub(super) fn agrees(agreed: &mut Option<Value>, tenant: Option<&Value>) -> bool {
    match (&agreed, tenant) {
        (Some(agreed), Some(tenant)) => alike(agreed, tenant),
        (None, Some(tenant)) => {
            *agreed = Some(tenant.clone());
            true
        }
        (_, None) => true,
    }
}

/// The same of a row, which one that says none is not `agreed` to be of where some is.
pub(super) fn is_of(agreed: &mut Option<Value>, said: Option<&Value>) -> bool {
    match said {
        Some(_) => agrees(agreed, said),
        None => agreed.is_none(),
    }
}

/// The place of the column of `entity` that says whose its rows are: none where each row is a tenant.
pub(super) fn tenant_of(entity: &EntityInfo) -> Option<usize> {
    entity.tenant.filter(|tenant| entity.key != [*tenant])
}

/// Whether `relation` says whose the rows of `E` are.
pub(super) fn is_of_tenant<E: Entity>(relation: &RelationInfo) -> bool {
    tenant_of(E::info()) == Some(relation.key)
}

/// The same as [`agrees`] of the rows `held` that those of `E` point to by `relation`. By the one
/// that says whose they are, the first of these is their tenant.
pub(super) fn agrees_by<E: Entity>(
    relation: &RelationInfo,
    held: &Held,
    agreed: &mut Option<Value>,
) -> bool {
    match is_of_tenant::<E>(relation) {
        true => {
            let first = held.columns.first();
            agrees(
                agreed,
                first.and_then(|row| row.value(relation.found_by().name)),
            )
        }
        false => held.tenants().all(|tenant| agrees(agreed, tenant)),
    }
}
