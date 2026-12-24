//! Covers `src/migrations/run.rs`: what ends a run before it holds a session.

use std::net::TcpListener;

use nest_rs_config::{Environment, var_name};
use nest_rs_core::EnvPrefix;

use crate::child::Folder;
use crate::url;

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

#[test]
fn an_undeclared_environment_is_said_by_what_changes_the_database_alone() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let at = url(&listener);
    drop(listener);
    let folder = Folder::new(&[]);
    let migrate = folder
        .on(&at)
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
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let at = url(&listener);
    drop(listener);
    let printed = Folder::new(&[])
        .on(&at)
        .var(var_name("database", "CONNECT_TIMEOUT_SECS"), "1")
        .run("up", 1);
    let end = printed.rfind("ERROR nothing was run\n").expect(&printed);
    assert!(
        printed[end..].contains("did not answer within the 1s of "),
        "{printed}"
    );
    assert!(!printed.contains("s3cr3t"), "{printed}");
}
