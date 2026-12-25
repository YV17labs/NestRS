//! In-process suites: no server.

#![allow(
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::panic,
    clippy::print_stdout,
    reason = "a suite fails by panicking and discards what it does not assert; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

#[path = "../harness/blog.rs"]
#[expect(dead_code, reason = "no row of it is read without a server")]
mod blog;
#[path = "../harness/child.rs"]
mod child;
mod migrations;
mod repo_scope;
mod testing;

/// A database's URL where no server listens: never the port of a dropped listener,
/// which another test may be given.
const CLOSED: &str = "postgres://app:s3cr3t@127.0.0.1:1/app?sslmode=disable";

/// A database's URL whose server is `listener`.
fn url(listener: &std::net::TcpListener) -> String {
    let port = listener.local_addr().expect("its address").port();
    format!("postgres://app:s3cr3t@127.0.0.1:{port}/app?sslmode=disable")
}
