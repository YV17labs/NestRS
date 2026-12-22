//! The [`Guard`](nest_rs_guards::Guard)s of a token endpoint: over a strategy
//! of the app's own, and over the clients this server registers.

mod client;
mod client_authentication;

pub use client::ClientGuard;
pub use client_authentication::ClientAuthenticationGuard;
