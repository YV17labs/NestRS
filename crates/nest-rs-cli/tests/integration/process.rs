//! Covers `src/process.rs`: a command the CLI runs, and a stop signal, from a terminal of its own or
//! sent to the CLI alone.

use std::fs;
use std::io::{Read, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::harness::{files_under, write_fake_workspace};

/// A program of the test's own, first on the `PATH` of [`nestrs`].
fn program(dir: &Path, name: &str, script: &str) {
    let path = dir.join("bin").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("#!/bin/sh\n{script}")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// `program`, its input and its output held by the test, in `dir` with the test's programs.
#[expect(
    clippy::disallowed_methods,
    reason = "the test's programs stand before those of the system"
)]
fn started(dir: &Path, program: &str, words: &[&str]) -> Child {
    let path = std::env::var("PATH").unwrap();
    Command::new(program)
        .args(words)
        .current_dir(dir)
        .env("PATH", format!("{}/bin:{path}", dir.display()))
        .env("SHELL", "/bin/sh")
        .env("NESTRS_NO_BOOTSTRAP", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("it runs")
}

/// Read `from` into `printed` until it holds `what`.
fn until(from: &mut impl Read, printed: &mut Vec<u8>, what: &str) {
    while !String::from_utf8_lossy(printed).contains(what) {
        let mut byte = [0];
        let read = from.read(&mut byte).unwrap();
        let said = String::from_utf8_lossy(printed);
        assert_ne!(read, 0, "no {what:?}: {said}");
        printed.extend(byte);
    }
}

/// What a shell prints on a terminal where `nestrs <words>` runs in `dir`, Ctrl-C being pressed once
/// `ready` is read: the last line is the shell's own, with the code it was given. `pressed` is a file
/// of `dir` from then on.
fn stopped(dir: &Path, words: &str) -> String {
    let nestrs = env!("CARGO_BIN_EXE_nestrs");
    // A shell that reads commands outlives Ctrl-C, and `sh -c` does not by itself.
    let line = format!("trap : INT; '{nestrs}' {words}; echo prompt $?");
    let mut terminal = started(dir, "script", &["-qec", &line, "/dev/null"]);
    let mut keys = terminal.stdin.take().unwrap();
    let mut screen = terminal.stdout.take().unwrap();
    let mut printed = Vec::new();
    until(&mut screen, &mut printed, "ready");
    keys.write_all(b"\x03").unwrap();
    until(&mut screen, &mut printed, "^C");
    fs::write(dir.join("pressed"), "").unwrap();
    screen.read_to_end(&mut printed).unwrap();
    terminal.wait().unwrap();
    String::from_utf8(printed).unwrap().replace("\r\n", "\n")
}

/// A command that ends with 3 one second after Ctrl-C, on its last line; or by itself, unheard.
const SLOW: &str = "trap 'sleep 1; echo last; exit 3' INT; echo ready; \
                    for turn in 1 2 3 4 5 6 7 8 9; do sleep 1; done; echo unheard";

/// Waits until the key was pressed.
const PRESSED: &str = "while [ ! -f \"$ROOT/pressed\" ]; do sleep 0.05; done";

/// A workspace whose list holds `1_a`, and whose `cargo` runs `script`, `$into` being the folder a
/// draft is given.
fn migrations(root: &Path, script: &str) {
    write_fake_workspace(root);
    for (path, text) in [
        (
            "crates/migrations/src/lib.rs",
            "const LIST: &[M] = migrations![\"1_a\"];\n",
        ),
        ("crates/migrations/sql/1_a.sql", "SELECT 1;\n\n-- down\n"),
        ("crates/seed/src/bin/draft.rs", "fn main() {}\n"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let script = format!(
        "ROOT='{}'\nwhile [ $# -gt 0 ]; do [ \"$1\" = --into ] && into=$2; shift; done\n{script}\n",
        root.display()
    );
    program(root, "cargo", &script);
}

/// What is in the crate `migrations`.
fn written(root: &Path) -> impl PartialEq + std::fmt::Debug + use<> {
    files_under(&root.join("crates/migrations"))
}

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
    assert_eq!(after, "^Clast\nprompt 130\n", "{printed}");
}

/// The key is pressed while the app ends, which hears it no more: it did all it was asked.
#[test]
fn a_key_pressed_before_the_write_writes_nothing_whatever_the_command_ends_with() {
    for words in [
        "g migration a",
        "g migration a --squash",
        "g migration 1_a --remove",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        migrations(
            root,
            &format!(
                "trap '' INT\n\
                 if [ -n \"$into\" ]; then\n  \
                   echo 'SELECT 1;' > \"$into/000000_a.sql\"\n  \
                   echo 'CREATE TABLE a ();' > \"$into/dump.sql\"\n  \
                   echo 1_a > \"$into/replaces.txt\"; echo me > \"$into/role.txt\"\n\
                 fi\n\
                 echo ready > /dev/tty\n{PRESSED}\necho '0 pending'"
            ),
        );
        let before = written(root);
        let printed = stopped(root, words);
        assert!(printed.ends_with("prompt 130\n"), "{words}: {printed}");
        assert_eq!(written(root), before, "{words}: {printed}");
    }
}

#[test]
fn a_write_that_began_is_ended_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    migrations(root, "echo 'SELECT 1;' > \"$into/000000_a.sql\"");
    // It formats the list, which stands with its new name.
    program(
        root,
        "rustfmt",
        &format!(
            "ROOT='{}'\necho ready > /dev/tty\n{PRESSED}\necho formatted > \"$ROOT/formatted\"\n",
            root.display()
        ),
    );
    let printed = stopped(root, "g migration a");
    let (_, after) = printed.split_once("ready\n").unwrap();
    assert!(after.starts_with("^CWrote 1 file\n"), "{printed}");
    assert!(after.ends_with("prompt 130\n"), "{printed}");
    assert!(root.join("formatted").exists(), "{printed}");
}

/// The terminal closes, or the machine stops, while it formats the list.
#[test]
fn whatever_signal_comes_a_write_that_began_is_done_whole() {
    for (signal, code) in [("HUP", 129), ("QUIT", 131), ("TERM", 143)] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        migrations(root, "echo 'SELECT 1;' > \"$into/000000_a.sql\"");
        program(root, "rustfmt", &format!("kill -{signal} $PPID"));
        let nestrs = started(root, env!("CARGO_BIN_EXE_nestrs"), &["g", "migration", "a"]);
        let output = nestrs.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        assert_eq!(output.status.code(), Some(code), "{signal}: {said}");
        assert!(said.contains("Wrote 1 file\n"), "{signal}: {said}");
    }
}

/// `nestrs <words>` in `dir`, once what it runs says it is ready, by its own process id.
fn ready(dir: &Path, words: &[&str]) -> (Child, String) {
    let mut nestrs = started(dir, env!("CARGO_BIN_EXE_nestrs"), words);
    let mut printed = Vec::new();
    let mut said = nestrs.stdout.take().unwrap();
    until(&mut said, &mut printed, "ready\n");
    nestrs.stdout = Some(said);
    let printed = String::from_utf8(printed).unwrap();
    let pid = printed.trim_end().trim_suffix(" ready");
    let pid = pid.lines().last().unwrap().to_owned();
    (nestrs, pid)
}

/// How long a test looks again after, and how many times before it says that a process hangs.
const TURN: Duration = Duration::from_millis(20);
const TURNS: usize = 1500;

fn kill(signal: &str, pid: &str) -> bool {
    let mut kill = Command::new("kill");
    kill.args([signal, pid]).stderr(Stdio::null());
    kill.status().unwrap().success()
}

#[test]
fn a_signal_to_the_cli_alone_reaches_what_it_waits_for() {
    // It says its last word, or hears no more than one that is asked to end.
    let heard = "trap 'echo heard; exit 0' TERM";
    for (words, signal, code) in [
        ("g migration a", "-TERM", 143),
        ("g migration a --squash", "-TERM", 143),
        ("g migration 1_a --remove", "-TERM", 143),
        ("g migration a", "-INT", 130),
        ("g migration a", "-HUP", 129),
        ("g migration 1_a --remove", "-QUIT", 131),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Said on the terminal the CLI was given: `--remove` reads the output of what it runs.
        let script =
            format!("{heard}\necho $$ ready > \"$ROOT/said\"\nwhile :; do sleep 0.05; done");
        migrations(root, &script);
        let before = written(root);
        let words: Vec<_> = words.split(' ').collect();
        let mut nestrs = started(root, env!("CARGO_BIN_EXE_nestrs"), &words);
        let pid = loop {
            let said = fs::read_to_string(root.join("said")).unwrap_or_default();
            if let Some(pid) = said.strip_suffix(" ready\n") {
                break pid.to_owned();
            }
            assert_eq!(nestrs.try_wait().unwrap(), None, "{words:?}: it runs none");
            std::thread::sleep(TURN);
        };
        // One no process hears, a `SIGKILL`, leaves no more behind.
        assert_eq!(written(root), before, "{words:?}");
        // Ctrl-C is waited for once, and no more: it is pressed until it ends.
        let ended = (0..TURNS).find_map(|turn| {
            if turn == 0 || signal == "-INT" {
                kill(signal, &nestrs.id().to_string());
            }
            std::thread::sleep(TURN);
            nestrs.try_wait().unwrap()
        });
        let ended = ended.unwrap_or_else(|| {
            kill("-KILL", &pid);
            nestrs.kill().unwrap();
            panic!("{words:?}: it waits on")
        });
        assert_eq!(ended.code(), Some(code), "{words:?}");
        assert!(!kill("-0", &pid), "{words:?}: it left what it ran");
        assert_eq!(written(root), before, "{words:?}");
    }
}

#[test]
fn what_nothing_follows_takes_the_place_of_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let says = "echo $$ ready\nread line\nexit 7";
    migrations(root, says);
    program(
        root,
        "just",
        &format!("[ \"$1\" = --version ] && exit 0\n{says}"),
    );
    for words in [&["run", "slow"][..], &["g", "migration", "--check"]] {
        let (mut nestrs, pid) = ready(root, words);
        assert_eq!(pid, nestrs.id().to_string(), "{words:?}");
        drop(nestrs.stdin.take());
        assert_eq!(nestrs.wait().unwrap().code(), Some(7), "{words:?}");
    }
}
