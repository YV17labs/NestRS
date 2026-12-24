//! Covers `src/migrations/lock.rs`: one run at a time changes a database.

use std::time::Duration;

use nest_rs_orm::__private::Waits;
use sqlx::Executor as _;

use crate::child::Folder;
use crate::lab::{Lab, last_event};

#[tokio::test]
async fn eight_runs_at_once_apply_each_migration_once() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[
        (
            "1_a",
            "CREATE TABLE a (n int);\nSELECT pg_sleep(0.1);\n\n-- down\nDROP TABLE a;\n",
        ),
        ("2_b", "CREATE TABLE b (n int);\n\n-- down\nDROP TABLE b;\n"),
        (
            "3_b_n",
            "-- outside a transaction\nCREATE INDEX CONCURRENTLY b_n ON b (n);\n\n-- down\n\
             DROP INDEX CONCURRENTLY b_n;\n",
        ),
    ]);
    let migrate = folder.on(lab.url());
    let runs: Vec<_> = (0..8).map(|_| migrate.start("up")).collect();
    let printed: Vec<String> = runs.into_iter().map(|run| run.exits(0)).collect();
    let applied = printed.concat().matches("migration applied").count();
    assert_eq!(applied, 3, "{printed:#?}");
    assert_eq!(lab.applied().await, ["1_a", "2_b", "3_b_n"]);
}

#[tokio::test]
async fn a_run_that_waits_says_who_holds_the_lock_then_gives_up() {
    let mut lab = Lab::new().await;
    lab.hold_the_lock().await;
    let holder: Vec<(i32,)> = lab.rows("SELECT pg_backend_pid()").await;
    let folder = Folder::new(&[]);
    let migrate = folder.on(lab.url()).json().waits(Waits {
        lock: Duration::from_millis(700),
        say: Duration::from_millis(300),
        ..Waits::default()
    });
    let printed = migrate.run("up", 1);
    let waiting = printed
        .matches("another run holds the migration lock: waiting")
        .count();
    assert!((2..=3).contains(&waiting), "at once, then again: {printed}");
    let end = last_event(&printed);
    assert_eq!(
        end["message"],
        "another run holds the migration lock: nothing was run"
    );
    assert_eq!(end["pid"], holder[0].0);
    assert!(end["waited_ms"].as_u64().expect("a wait") >= 700);
    assert!(end["since"].as_str().expect("a time").ends_with(" UTC"));
    assert!(end["from"].is_string(), "{end}");
    assert!(lab.is("to_regclass('nestrs_migrations') IS NULL").await);
}

#[tokio::test]
async fn a_run_killed_leaves_the_lock_to_the_one_that_waits() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[(
        "1_a",
        "CREATE TABLE a (n int);\nSELECT pg_advisory_xact_lock(1);\n\n-- down\nDROP TABLE a;\n",
    )]);
    let migrate = folder.on(lab.url());
    let mut gate = lab.session().await;
    gate.execute("SELECT pg_advisory_lock(1)")
        .await
        .expect("held");
    let first = migrate.start("up");
    lab.until(1, "wait_event_type = 'Lock'").await;
    let second = migrate.start("up");
    lab.until(2, "true").await;

    first.signal("KILL");
    assert_eq!(first.end().0, None, "by the signal");
    lab.until(1, "true").await;
    gate.execute("SELECT pg_advisory_unlock(1)")
        .await
        .expect("open");
    let printed = second.exits(0);
    assert!(printed.contains("migration applied"), "{printed}");
    assert_eq!(lab.applied().await, ["1_a"]);
}
