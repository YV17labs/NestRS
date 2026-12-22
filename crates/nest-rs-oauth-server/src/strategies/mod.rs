//! The [`Strategy`](nest_rs_authn::Strategy) implementations a token endpoint
//! authenticates its clients with.

mod client_secret_basic;

pub use client_secret_basic::ClientSecretBasicStrategy;
