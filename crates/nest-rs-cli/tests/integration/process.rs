//! Covers `src/process.rs`: a command the CLI runs, stopped by Ctrl-C on a terminal of its own.

use std::fs;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::harness::write_fake_workspace;

/// A program of the test's own, first on the `PATH` of [`stopped`].
fn program(dir: &Path, name: &str, script: &str) {
    let path = dir.join("bin").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// What a shell prints on a terminal where `nestrs <words>` runs in `dir`, Ctrl-C being pressed once
/// `ready` is read: the last line is the shell's own, with the code it was given.
#[expect(
    clippy::disallowed_methods,
    reason = "the test's programs stand before those of the system"
)]
fn stopped(dir: &Path, words: &str) -> String {
    let path = std::env::var("PATH").unwrap();
    let nestrs = env!("CARGO_BIN_EXE_nestrs");
    // A shell that reads commands outlives Ctrl-C, and `sh -c` does not by itself.
    let line = format!("trap : INT; '{nestrs}' {words}; echo prompt $?");
    let mut terminal = Command::new("script")
        .args(["-qec", &line, "/dev/null"])
        .current_dir(dir)
        .env("PATH", format!("{}/bin:{path}", dir.display()))
        .env("SHELL", "/bin/sh")
        .env("NESTRS_NO_BOOTSTRAP", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("`script` runs");
    let mut keys = terminal.stdin.take().unwrap();
    let mut screen = terminal.stdout.take().unwrap();
    let mut printed = Vec::new();
    while !String::from_utf8_lossy(&printed).contains("ready") {
        let mut byte = [0];
        let read = screen.read(&mut byte).unwrap();
        let said = String::from_utf8_lossy(&printed);
        assert_ne!(read, 0, "it was never ready: {said}");
        printed.extend(byte);
    }
    keys.write_all(b"\x03").unwrap();
    screen.read_to_end(&mut printed).unwrap();
    terminal.wait().unwrap();
    String::from_utf8(printed).unwrap().replace("\r\n", "\n")
}

/// A command that ends with 3 one second after Ctrl-C, on its last line; or by itself, unheard.
const SLOW: &str = "trap 'sleep 1; echo last; exit 3' INT; echo ready; \
                    for turn in 1 2 3 4 5 6 7 8 9; do sleep 1; done; echo unheard";

#[test]
fn the_shell_gets_its_prompt_after_the_last_line_of_what_ran() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Justfile"), format!("slow:\n    @{SLOW}\n")).unwrap();
    let printed = stopped(dir.path(), "run slow");
    let (_, after) = printed.split_once("ready").unwrap();
    let last = after.find("last").expect(&printed);
    let prompt = after.find("prompt").expect(&printed);
    assert!(last < prompt, "{printed}");
    assert!(after.ends_with("prompt 3\n"), "{printed}");
}

#[test]
fn a_failure_after_it_adds_no_line() {
    let dir = tempfile::tempdir().unwrap();
    let cargo = format!("[ \"$1\" = --version ] && exit 0\n{SLOW}\n");
    program(dir.path(), "cargo", &cargo);
    let printed = stopped(dir.path(), "update --force");
    let (_, after) = printed.split_once("ready\n").unwrap();
    assert_eq!(after, "^Clast\nprompt 3\n", "{printed}");
}

#[test]
fn once_the_command_ended_it_ends_the_cli_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_fake_workspace(root);
    for (path, text) in [
        (
            "crates/migrations/src/lib.rs",
            "const LIST: &[M] = migrations![];\n",
        ),
        ("crates/seed/src/bin/draft.rs", "fn main() {}\n"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fs::create_dir_all(root.join("crates/migrations/sql")).unwrap();
    program(
        root,
        "cargo",
        "while [ $# -gt 0 ]; do [ \"$1\" = --into ] && into=$2; shift; done\n\
         echo 'SELECT 1;' > \"$into/000000_a.sql\"\n",
    );
    // The CLI waits for it, and runs it with no terminal: it says when, and outlives the key.
    program(
        root,
        "rustfmt",
        "trap '' INT; echo ready > /dev/tty; sleep 5\n",
    );
    let printed = stopped(root, "g migration a");
    let (_, after) = printed.split_once("ready\n").unwrap();
    assert_eq!(after, "^Cprompt 130\n", "{printed}");
}
