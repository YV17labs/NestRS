//! The services this crate provides, signing and verifying a credential.

mod jwt;

#[cfg(test)]
pub(crate) use jwt::JWKS_FAMILIES;
pub(crate) use jwt::one_of;
pub use jwt::{JwtKey, JwtOptions, JwtService, forger, sign_unchecked};
