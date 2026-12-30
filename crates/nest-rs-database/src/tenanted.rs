//! [`Tenanted`] — an entity whose rows each belong to one tenant.

use crate::condition::Condition;
use crate::entity::Entity;

/// An entity whose rows each belong to one tenant, by the column marked `#[column(tenant)]`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` names no tenant",
    label = "no column says whose its rows are",
    note = "mark that column `#[column(tenant)]`, or grant it past the tenant, on the builder itself: every tenant's rows are then read"
)]
pub trait Tenanted: Entity {
    /// What a tenant is known by.
    type Tenant;

    /// The rows of `tenant`.
    fn of_tenant(tenant: Self::Tenant) -> Condition<Self>;
}
