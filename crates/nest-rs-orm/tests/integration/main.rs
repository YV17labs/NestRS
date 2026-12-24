//! In-process suites: no server.

#![allow(
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::panic,
    clippy::print_stdout,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

#[path = "../harness/child.rs"]
mod child;
mod migrations;
mod testing;

/// A database's URL whose server is `listener`.
fn url(listener: &std::net::TcpListener) -> String {
    let port = listener.local_addr().expect("its address").port();
    format!("postgres://app:s3cr3t@127.0.0.1:{port}/app?sslmode=disable")
}
