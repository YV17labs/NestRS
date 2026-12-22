use nest_rs::core::module;

use super::guard::AuthnGuard;
use super::strategy::AuthnStrategy;

#[module(
    imports = [nest_rs::authn::AuthnModule],
    providers = [AuthnStrategy, AuthnGuard],
)]
pub struct AuthnModule;
