//! In-process testing harness for nestrs.
//!
//! [`HeadlessApp::builder`] boots an app's real DI graph (same four-phase
//! [`AppBuilder`](nest_rs_core::AppBuilder) build, access-graph enforced) with
//! no transport, for a worker or a scheduler; it links no HTTP stack. With the
//! `http` feature, `TestApp` boots the same graph and drives its HTTP stack,
//! the edge included, through a `TestClient` without binding a socket.
//! GraphQL, OpenAPI and MCP self-mount over HTTP, so one client drives every
//! surface.
//!
//! Both boot the module the app's `main` boots, so its app-wide layer pools
//! run in the suite as they do in the binary, and both arm the outbox of an
//! app binding a store and a queue backend (feature `queue`), as its relay
//! does at boot.
//!
//! Override providers with [`override_dyn`](TestAppBuilder::override_dyn) /
//! [`override_value`](TestAppBuilder::override_value). Boot on a throwaway
//! database with `ephemeral_database` (feature `orm`), run a service in a unit
//! of the app's binding with `unit` and `system_unit` (features `authz`,
//! `database`), and sign the bearers the app verifies with a key of the test's
//! own with `ephemeral_signing_key` and `TestApp::bearer` (feature `authn`).
//! Read back the mails an app sends and pushes, which then reach no server,
//! with `mail_capture` and its app's `mail()`, and look at one in a browser with `preview`
//! (feature `mail`). Name the country each address is in with `countries` (feature `geoip`).
//!
//! [`LogCapture`] covers the other half of a transport's contract: the events
//! it emits. A denial that fails closed but logs nothing passes every response
//! assertion — and is exactly what nobody can debug at 3am.
//!
//! [`printed()`] is its twin for a failure: everything an error prints, however
//! it is read, so a test can assert what it never quotes.
//!
//! [`locale()`] is a language a test names itself, without a booted app that speaks it.
//!
//! [`url_on`], [`url_as`] and [`url_at`] put the suite's own URL on a test's
//! own database, as its own user or at a proxy's address, keeping everything
//! else the deployment set.
//!
//! With the `tls` feature, `TestAuthority` issues the certificates a TLS double
//! presents, `HttpsPeer` is the server an HTTP client under test calls, and
//! `Upstream` is the development service a double in front of it dials.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]
#![expect(
    clippy::panic,
    clippy::expect_used,
    reason = "a test harness fails the test it runs in by panicking, as assert! does"
)]

// An edge module keeps its namespace and gets no root re-export: `graphql::`
// and `ws::` say which protocol a name belongs to, and that is the scheme every
// multi-edge crate here already follows (`nest-rs-authz`, `nest-rs-seaorm`).
// Re-exporting both ways gave each type two paths, and this crate was already
// spelling one of them two ways 200 lines apart.
mod app;
#[cfg(feature = "http")]
mod client;
#[cfg(feature = "geoip")]
mod country_file;
#[cfg(unix)]
mod cpu_time;
mod env;
#[cfg(feature = "http")]
mod form;
mod headless;
mod locale;
mod logs;
#[cfg(feature = "mail")]
mod mail_capture;
/// Driving the MCP endpoint over the HTTP test client (feature `http`).
#[cfg(feature = "http")]
pub mod mcp;
mod package;
#[cfg(feature = "mail")]
mod preview;
mod printed;
#[cfg(feature = "http")]
mod response;
#[cfg(feature = "authn")]
mod signer;
mod still_clock;
#[cfg(feature = "database")]
mod unit;
mod url;
#[cfg(feature = "http")]
mod urlencoded;
mod wait;

#[cfg(feature = "tls")]
mod https_peer;
#[cfg(feature = "tls")]
mod tls;
#[cfg(feature = "tls")]
mod upstream;
#[cfg(feature = "tls")]
pub use https_peer::{HttpsPeer, PeerAnswer, PeerRequest};
#[cfg(feature = "tls")]
pub use tls::{TestAuthority, TestCertificate, system_connector};
#[cfg(feature = "tls")]
pub use upstream::Upstream;

#[cfg(feature = "orm")]
mod database;
#[cfg(feature = "orm")]
pub use database::EphemeralDatabase;

/// Driving a GraphQL subscription over graphql-transport-ws (feature
/// `graphql`).
#[cfg(feature = "graphql")]
pub mod graphql;

/// Driving a WS gateway over a real upgrade (feature `ws`).
#[cfg(feature = "ws")]
pub mod ws;

/// The queue backend kit (feature `queue`).
#[cfg(feature = "queue")]
pub mod queue;

#[cfg(feature = "http")]
pub use app::TestApp;
pub use app::TestAppBuilder;
pub use env::load_project_env;
pub use headless::{HeadlessApp, TransportHandle};
pub use locale::locale;
pub use logs::{CapturedEvent, CapturedSpan, LogCapture};
#[cfg(feature = "mail")]
pub use mail_capture::MailCapture;
#[cfg(feature = "mail")]
pub use preview::preview;
pub use printed::printed;
pub use url::{url_as, url_at, url_on};
pub use wait::{wait_for, wait_until};

#[cfg(feature = "http")]
pub use client::{TestClient, TestRequestBuilder};
#[cfg(feature = "http")]
pub use form::{TestForm, TestFormField};
#[cfg(feature = "http")]
pub use response::{TestJson, TestJsonArray, TestJsonObject, TestJsonValue, TestResponse};

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::app::on_database;
    #[cfg(feature = "geoip")]
    pub use crate::country_file::country_file;
    #[cfg(unix)]
    pub use crate::cpu_time::{assert_linear, thread_cpu_time};
    pub use crate::still_clock::StillClock;

    /// What `queue_kit!` expands to: the cases and the runner each one goes through.
    #[cfg(feature = "queue")]
    pub mod queue {
        pub use crate::queue::kit::{cases, run};
    }
}
