//! The [`Guard`](nest_rs_guards::Guard)s this crate provides: the one resolving
//! a request's principal, and the one keeping a route to development.

mod authn;
mod development_only;

pub use authn::{AuthnGuard, Verdict, authenticate, check_unit};
pub use development_only::DevelopmentOnlyGuard;
