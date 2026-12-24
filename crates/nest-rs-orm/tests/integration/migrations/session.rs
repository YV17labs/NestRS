//! Covers `src/migrations/session.rs`: a signal while the server does not answer.

use std::net::TcpListener;

use crate::child::Folder;
use crate::url;

/// Whether the process catches each of `signals` by a handler of its own.
fn catches(pid: u32, signals: &[u32]) -> bool {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("its status");
    let caught = status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .expect(&status);
    let caught = u64::from_str_radix(caught.trim(), 16).expect("a mask");
    signals.iter().all(|signal| caught >> (signal - 1) & 1 == 1)
}

#[test]
fn a_signal_while_connecting_ends_the_run_with_nothing_run() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let folder = Folder::new(&[]);
    let running = folder.on(&url(&listener)).start("up");
    let _silent = listener.accept().expect("it dials");
    assert!(catches(running.0.id(), &[2, 15]), "SIGINT and SIGTERM");
    running.signal("TERM");
    let printed = running.exits(143);
    assert!(
        printed.ends_with(
            "ERROR migration run stopped\n      signal     SIGTERM\n      outcome    nothing was run\n"
        ),
        "{printed}"
    );
}
