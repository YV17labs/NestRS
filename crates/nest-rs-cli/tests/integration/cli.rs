//! The bare command surface: `version`, `about`, `--help`, and `run`'s toolchain
//! probe.

use std::process::Command;

use crate::harness::write_fake_workspace;

#[test]
fn version_prints_single_line() {
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .arg("version")
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.trim();
    assert!(line.starts_with("NestRS "));
    assert!(!line.contains('\n'));
}

#[test]
fn about_prints_metadata_block() {
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .arg("about")
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Version:"));
    assert!(stdout.contains("Tagline:"));
    assert!(stdout.contains("Yoann Vanitou"));
    let documentation = format!(
        "Documentation: {}/{}.x/cli/\n",
        env!("CARGO_PKG_HOMEPAGE").trim_end_matches('/'),
        env!("CARGO_PKG_VERSION_MAJOR")
    );
    assert!(stdout.contains(&documentation), "{stdout}");
}

#[test]
fn run_subcommand_is_listed_in_help() {
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .arg("--help")
        .output()
        .unwrap();

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("run"));
}

#[test]
fn run_without_toolchain_and_no_bootstrap_errors_clearly() {
    // Hide just/bacon/cargo from the child, so the bootstrap-disabled path must
    // report a manual-install hint.
    let empty = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["run", "--no-bootstrap", "dev"])
        .env("PATH", empty.path())
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("just"), "stderr: {stderr}");
    assert!(stderr.contains("cargo install"), "stderr: {stderr}");
}

/// `--version` / `-V` are accepted.
#[test]
fn version_is_also_reachable_through_the_conventional_flags() {
    for flag in ["--version", "-V"] {
        let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success(), "`nestrs {flag}` must succeed");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.trim().starts_with("NestRS "),
            "`nestrs {flag}` must print the same line as `nestrs version`: {stdout}",
        );
    }
}

/// `nestrs info | head -3`: the reader has read what it wanted.
#[test]
fn a_command_whose_reader_left_is_done_whole() {
    let dir = tempfile::tempdir().unwrap();
    write_fake_workspace(dir.path());
    for args in [
        &["info"][..],
        &["--version"],
        &["about"],
        &["g", "feature", "posts"],
    ] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
            .args(args)
            .current_dir(dir.path())
            .stdout(writer)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {said}");
        assert!(!said.contains("stdout"), "{args:?}: {said}");
    }
    assert!(
        dir.path()
            .join("crates/features/src/posts/module.rs")
            .is_file()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn what_the_system_refuses_to_print_is_said_once_and_ends_with_1() {
    let dir = tempfile::tempdir().unwrap();
    for args in ["info", "--version"] {
        let full = std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_nestrs"))
            .arg(args)
            .current_dir(dir.path())
            .stdout(full)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args}: {said}");
        assert_eq!(said.matches("cannot write to stdout").count(), 1, "{said}");
    }
}
