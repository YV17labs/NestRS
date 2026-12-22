use crate::authz::AuthzAbility;

pub type AuthzGuard = nest_rs::authz::AuthzGuard<AuthzAbility>;
