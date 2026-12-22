use super::strategy::AuthnStrategy;

pub type AuthnGuard = nest_rs::authn::AuthnGuard<AuthnStrategy>;
