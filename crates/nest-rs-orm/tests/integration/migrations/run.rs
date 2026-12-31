//! Covers `src/migrations/run.rs`: what ends a run before it holds a session.

use std::net::TcpListener;

use nest_rs_config::{Environment, var_name};
use nest_rs_core::EnvPrefix;

use crate::child::Folder;
use crate::{CLOSED, url};

#[test]
fn what_it_does_not_take_is_refused_before_anything_is_dialled() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("it accepts at once");
    let folder = Folder::new(&[]);
    let migrate = folder.on(&url(&listener));
    let printed = migrate.run("postgres://app:s3cr3t@db/app", 1);
    assert!(
        printed.starts_with("ERROR nothing was run\n      why        migrate takes up "),
        "{printed}"
    );
    assert!(!printed.contains("s3cr3t"), "{printed}");
    for (variable, value) in [
        (EnvPrefix::var("LOG_FORMAT"), "s3cr3t"),
        (var_name("database", "POOLER"), "transaction"),
    ] {
        let printed = migrate.clone().var(variable.clone(), value).run("up", 1);
        assert!(printed.contains("nothing was run"), "{printed}");
        assert!(printed.contains(&variable), "{printed}");
        assert!(!printed.contains("s3cr3t"), "{printed}");
    }
    assert!(listener.accept().is_err(), "it dialled");
}

/// Whoever left the variable set that lists it: no statement runs over a list with a hole in it.
#[test]
fn a_list_with_a_line_left_to_write_answers_status_alone() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("it accepts at once");
    let folder = Folder::new(&[
        ("1_post", "SELECT 1;\n\n-- down\n"),
        ("2_rank", "-- to write: the rank\n\n-- down\n"),
    ]);
    let migrate = folder.on(&url(&listener));
    for words in [
        "up",
        "up --to 1_post",
        "up --dry-run",
        "down",
        "down --dry-run",
        "fresh",
        "refresh",
        "reset",
    ] {
        let printed = migrate.run(words, 1);
        let why = "ERROR nothing was run\n      why        migration `2_rank` still has a line to write\n";
        assert!(printed.ends_with(why), "{words}: {printed}");
    }
    assert!(listener.accept().is_err(), "it dialled");
}

#[test]
fn an_undeclared_environment_is_said_by_what_changes_the_database_alone() {
    let folder = Folder::new(&[]);
    let migrate = folder
        .on(CLOSED)
        .var(Environment::var_name(), "")
        .var(var_name("database", "CONNECT_TIMEOUT_SECS"), "1");
    let started = ["up", "status", "up --dry-run"].map(|words| migrate.start(words));
    let said = started.map(|running| {
        let printed = running.exits(1);
        printed.contains("no environment declared; running as production")
    });
    assert_eq!(said, [true, false, false]);
}

#[test]
fn a_database_that_does_not_answer_is_said_as_the_pool_says_it() {
    let printed = Folder::new(&[])
        .on(CLOSED)
        .var(var_name("database", "CONNECT_TIMEOUT_SECS"), "1")
        .run("up", 1);
    let end = printed.rfind("ERROR nothing was run\n").expect(&printed);
    assert!(
        printed[end..].contains("did not answer within the 1s of "),
        "{printed}"
    );
    assert!(!printed.contains("s3cr3t"), "{printed}");
}
