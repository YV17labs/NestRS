use nest_rs::core::module;

use super::ability::AuthzAbility;
use super::guard::AuthzGuard;

#[module(providers = [AuthzAbility, AuthzGuard])]
pub struct AuthzModule;
