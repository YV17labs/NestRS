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
mod exposure;
mod graphql;
mod migrations;
mod repo;
mod repo_aggregate;
mod repo_chunks;
mod repo_deletion;
mod repo_insert;
mod repo_insert_many;
mod repo_lock;
mod repo_scope;
mod repo_update;
mod slug;
mod testing;

/// A database's URL where no server listens: never the port of a dropped listener,
/// which another test may be given.
const CLOSED: &str = "postgres://app:s3cr3t@127.0.0.1:1/app?sslmode=disable";

/// What `body` answers in a unit of work of `of`'s where no server listens: what it sends fails.
async fn unserved<T: Send>(
    of: blog::For,
    body: impl Future<Output = Result<T, nest_rs_orm::__private::RepoError>> + Send,
) -> Result<T, blog::Failed> {
    let config = nest_rs_database::__private::DatabaseConfig {
        url: CLOSED.into(),
        ..Default::default()
    };
    let pool = nest_rs_database::__private::DatabasePool::new(&config);
    blog::unit(pool.expect("a URL it takes"), of, body).await
}

/// A database's URL whose server is `listener`.
fn url(listener: &std::net::TcpListener) -> String {
    let port = listener.local_addr().expect("its address").port();
    format!("postgres://app:s3cr3t@127.0.0.1:{port}/app?sslmode=disable")
}
