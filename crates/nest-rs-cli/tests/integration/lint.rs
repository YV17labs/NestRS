//! `nestrs lint` — the naming rule, as the command a project's CI runs.
//!
//! The rule is unit-tested beside its code; these prove the exit codes a CI
//! depends on.

use std::fs;
use std::process::Command;

use tempfile::TempDir;

fn project(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("crates/features/src");
    fs::create_dir_all(&src).unwrap();
    for (name, body) in files {
        let file = src.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, body).unwrap();
    }
    fs::write(
        dir.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\", \"apps/*\"]\n",
    )
    .unwrap();
    dir
}

fn lint(dir: &TempDir) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_nestrs"))
        .args(["lint", "--path"])
        .arg(dir.path())
        .output()
        .unwrap()
}

#[test]
fn a_tree_named_for_what_it_declares_exits_zero() {
    let dir = project(&[("connection.rs", "pub struct RedisConnection;")]);
    let out = lint(&dir);

    assert!(
        out.status.success(),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 files checked"));
}

#[test]
fn a_file_named_for_a_slot_fails_the_command() {
    let dir = project(&[("principal.rs", "pub struct DeskOperator;")]);
    let out = lint(&dir);

    assert!(!out.status.success(), "a printed lint nobody's CI can fail");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("principal"), "{said}");
    assert!(said.contains("DeskOperator"), "{said}");
}

/// The refusal and its remedy are the command's output, the count its error.
#[test]
fn a_name_that_does_not_lead_to_its_file_fails_the_command() {
    let dir = project(&[(
        "chat/ws/gateway.rs",
        "use nest_rs::ws::gateway;\n#[gateway(path = \"/chat\")]\npub struct ChatSocket;",
    )]);
    let out = lint(&dir);

    assert!(!out.status.success(), "a printed lint nobody's CI can fail");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("name it `ChatGateway`"), "{said}");
    let counted = String::from_utf8_lossy(&out.stderr);
    assert!(
        counted.contains("1 name breaks the naming law in 1 of the 1 files checked"),
        "{counted}"
    );
}

/// A file the rule reads and Rust's parser refuses is a file it could not
/// judge: the command fails, naming it where the parser stopped.
#[test]
fn a_file_that_does_not_parse_fails_the_command_naming_where() {
    let dir = project(&[("connection.rs", "pub struct RedisConnection;\nfn half(\n")]);
    let out = lint(&dir);

    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success(), "a file left unjudged passes: {said}");
    assert!(
        said.contains("crates/features/src/connection.rs:2:8"),
        "the file, then the delimiter it left open: {said}"
    );
}

/// Whether the first word of a name is asked depends on that manifest, so one the
/// command cannot read leaves every file under it unjudged.
#[test]
fn a_root_manifest_that_does_not_parse_fails_the_command_naming_it() {
    let dir = project(&[("connection.rs", "pub struct RedisConnection;")]);
    fs::write(dir.path().join("Cargo.toml"), "[half").unwrap();
    let out = lint(&dir);

    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("cannot parse `") && said.contains("Cargo.toml"),
        "{said}"
    );
}
