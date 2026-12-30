//! trybuild snapshots of every decorator's refusals, one fixture folder per
//! umbrella module, written through `nest_rs::`.
//!
//! One crate, one `TestCases`: ring's build script tracks the crate under test
//! (cargo#16134), so suites spread over crates rebuild ring for each other.
//!
//! A refusal that lists a trait's implementors lists what the build links, so
//! each test pins its snapshots to one feature set: the crate's default, `graphql`
//! alone for what a build without `authz` and `seaorm` says, and no feature for
//! what a kernel decorator's key says in a build without its capability.

#[cfg(all(
    feature = "authn",
    feature = "authz",
    feature = "config",
    feature = "events",
    feature = "graphql",
    feature = "health",
    feature = "http",
    feature = "i18n",
    feature = "mail",
    feature = "mcp",
    feature = "oauth-resource",
    feature = "queue",
    feature = "resilience",
    feature = "schedule",
    feature = "seaorm",
    feature = "static-files",
    feature = "ws",
    not(feature = "redis-queue"),
    not(feature = "redis-schedule"),
    not(feature = "redis-throttler"),
    not(feature = "seaorm-schedule"),
    not(feature = "testing"),
))]
#[test]
fn every_decorator_refuses_in_the_words_pinned() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/integration/diagnostics/authn/*.rs");
    t.compile_fail("tests/integration/diagnostics/authz/*.rs");
    t.compile_fail("tests/integration/diagnostics/config/*.rs");
    t.compile_fail("tests/integration/diagnostics/core/*.rs");
    t.compile_fail("tests/integration/diagnostics/database/*.rs");
    t.compile_fail("tests/integration/diagnostics/events/*.rs");
    t.compile_fail("tests/integration/diagnostics/graphql/*.rs");
    t.compile_fail("tests/integration/diagnostics/health/*.rs");
    t.compile_fail("tests/integration/diagnostics/http/*.rs");
    t.compile_fail("tests/integration/diagnostics/i18n/*.rs");
    t.compile_fail("tests/integration/diagnostics/mail/*.rs");
    t.compile_fail("tests/integration/diagnostics/mcp/*.rs");
    t.compile_fail("tests/integration/diagnostics/oauth/resource/*.rs");
    t.compile_fail("tests/integration/diagnostics/queue/*.rs");
    t.compile_fail("tests/integration/diagnostics/resilience/*.rs");
    t.compile_fail("tests/integration/diagnostics/schedule/*.rs");
    t.compile_fail("tests/integration/diagnostics/seaorm/*.rs");
    t.compile_fail("tests/integration/diagnostics/static_files/*.rs");
    t.compile_fail("tests/integration/diagnostics/ws/*.rs");
}

/// What an attribute says when its expansion needs a feature the build lacks:
/// run by `just test` as `--no-default-features --features graphql`.
#[cfg(all(
    feature = "graphql",
    not(feature = "http"),
    not(feature = "seaorm"),
    not(feature = "ws"),
    not(feature = "mcp"),
))]
#[test]
fn an_attribute_names_the_feature_its_expansion_needs() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/integration/diagnostics/graphql/alone/*.rs");
}

/// What a decorator's key says when it needs a feature the build lacks: run by
/// `just test` as `--no-default-features --features seaorm`.
#[cfg(all(
    feature = "seaorm",
    not(feature = "graphql"),
    not(feature = "http"),
    not(feature = "ws"),
    not(feature = "mcp"),
))]
#[test]
fn an_exposed_entity_names_the_feature_its_graphql_key_needs() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/integration/diagnostics/seaorm/alone/*.rs");
}

/// What a kernel decorator's key says when its expansion needs a feature the build
/// lacks: run by `just test` as `--no-default-features`.
#[cfg(not(any(
    feature = "authn",
    feature = "authz",
    feature = "config",
    feature = "events",
    feature = "graphql",
    feature = "health",
    feature = "http",
    feature = "mail",
    feature = "mcp",
    feature = "oauth-resource",
    feature = "queue",
    feature = "redis-health",
    feature = "redis-queue",
    feature = "redis-schedule",
    feature = "redis-throttler",
    feature = "resilience",
    feature = "schedule",
    feature = "seaorm",
    feature = "seaorm-schedule",
    feature = "static-files",
    feature = "testing",
    feature = "ws",
)))]
#[test]
fn a_key_names_the_feature_its_expansion_needs() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/integration/diagnostics/core/alone/*.rs");
}
