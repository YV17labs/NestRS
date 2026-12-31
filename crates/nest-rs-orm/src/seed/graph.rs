//! [`Graph`] — what the calls that one call of a factory starts share.

use std::any::TypeId;

use nest_rs_database::__private::{Entity, RelationInfo};

use super::held::Held;
use super::tenants::{Tenants, tenant_of};

/// What the calls that one call of a factory starts share, itself included.
#[derive(Default)]
pub struct Graph {
    pub(super) tenants: Tenants,
    /// The rows of each `.among`, the nearest call's last, and whether a call chose among them.
    pub(super) among: Vec<(Held, bool)>,
    /// How many of them wait for the one that runs.
    pub(super) depth: usize,
    /// How many rows it takes for the lists chosen among so far to meet in every way, 0 before one is.
    pub(super) turns: usize,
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

/// Whether `relation` says whose the rows of `E` are.
pub(super) fn is_of_tenant<E: Entity>(relation: &RelationInfo) -> bool {
    tenant_of(E::info()) == Some(relation.key)
}

/// Whether the rows `held`, that those of `E` point to by `relation`, are of the tenants agreed on. By
/// the one that says whose they are, the first of these is their tenant.
pub(super) fn agrees_by<E: Entity>(
    relation: &RelationInfo,
    held: &Held,
    tenants: &mut Tenants,
) -> bool {
    let first = held.columns.first().filter(|_| is_of_tenant::<E>(relation));
    let first = first.and_then(|row| row.value(relation.found_by().name));
    tenants.agree(E::info(), first) && held.agree(tenants)
}
