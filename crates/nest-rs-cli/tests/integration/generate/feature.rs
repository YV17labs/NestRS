//! `nestrs g feature` — the port with no transport.

use crate::harness::{files_under, run_err, run_ok, write_fake_workspace};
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

/// `lib.rs` and `main.rs` are a crate's roots and `src/bin/` its binaries, so a module of
/// that name has another file than its own.
#[test]
fn a_name_rust_gives_a_file_of_its_own_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    let before = files_under(dir.path());
    for name in ["lib", "main", "bin"] {
        let refused = run_err(dir.path(), &["g", "feature", name]);
        assert!(
            refused.contains(&format!("`{name}` is reserved")),
            "{refused}"
        );
        assert_eq!(files_under(dir.path()), before, "{name}");
    }
}

#[test]
fn a_feature_is_never_written_beside_a_file_of_its_name() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    fs::write(dir.path().join("crates/features/src/posts.rs"), "").unwrap();
    let before = files_under(dir.path());

    let refused = run_err(dir.path(), &["g", "feature", "posts"]);

    assert!(
        refused.contains("module `posts` already exists at")
            && refused.contains("crates/features/src/posts.rs"),
        "{refused}"
    );
    assert_eq!(files_under(dir.path()), before, "a refusal writes nothing");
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
