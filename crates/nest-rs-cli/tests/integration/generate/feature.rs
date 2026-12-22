//! `nestrs g feature` — the port with no transport.

use crate::harness::{run_ok, write_fake_workspace};
use std::fs;

#[test]
fn generate_feature_creates_port_and_wires_lib() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());

    let stdout = run_ok(
        dir.path(),
        &["g", "feature", "posts", "-p", dir.path().to_str().unwrap()],
    );
    assert_reference_resolves_where_the_reader_is(&stdout);
    assert!(
        stdout
            .lines()
            .any(|line| line == "  DB-backed?        nestrs g entity posts")
            && !stdout.contains("nestrs g resource"),
        "`g resource` refuses the feature just written: {stdout}"
    );
    run_ok(
        dir.path(),
        &[
            "g",
            "entity",
            "posts",
            "--dry-run",
            "-p",
            dir.path().to_str().unwrap(),
        ],
    );

    let feature = dir.path().join("crates/features/src/posts");
    assert!(feature.join("mod.rs").is_file());
    assert!(feature.join("module.rs").is_file());
    assert!(feature.join("service.rs").is_file());
    // no transport yet
    assert!(!feature.join("http").exists());

    let lib = fs::read_to_string(dir.path().join("crates/features/src/lib.rs")).unwrap();
    assert!(lib.contains("pub mod posts;"));
}

/// The printed next steps name the `users/` exemplar by the URL the scaffolded
/// README cites, at the tag the binary is cut from, not a path missing from the
/// reader's workspace.
fn assert_reference_resolves_where_the_reader_is(stdout: &str) {
    let line = stdout
        .lines()
        .find(|l| l.trim_start().starts_with("Reference:"))
        .unwrap_or_else(|| panic!("`g feature` prints a Reference line: {stdout}"));
    let url = format!(
        "{}/tree/v{}/demo/crates/features/src/users",
        env!("CARGO_PKG_REPOSITORY").trim_end_matches('/'),
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        line.trim_start().strip_prefix("Reference:").map(str::trim),
        Some(url.as_str()),
        "{line}"
    );
}
