//! Covers `src/migrations/session.rs`: a signal stops the work on the server, and the
//! next run finishes it.

use std::time::{Duration, Instant};

use nest_rs_orm::__private::Waits;
use nest_rs_testing::wait_until;
use sqlx::{Connection as _, Executor as _};

use crate::child::{Folder, Running};
use crate::lab::{Lab, Role, last_event};
use crate::relay::Relay;

/// A row, and what a statement waits on for as long as `gate` holds one: `held` anywhere,
/// an index's expression included, `wait` in a trigger.
const BASE: &str = "\
CREATE TABLE post (id int, title text, slug text);
INSERT INTO post VALUES (1, 'one');
CREATE TABLE gate (n int);
INSERT INTO gate VALUES (1);
CREATE FUNCTION held(said text) RETURNS text LANGUAGE plpgsql IMMUTABLE AS $$ BEGIN
    WHILE EXISTS (SELECT FROM public.gate) LOOP PERFORM pg_sleep(0.02); END LOOP;
    RETURN said;
END $$;
CREATE FUNCTION wait() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
    WHILE EXISTS (SELECT FROM public.gate) LOOP PERFORM pg_sleep(0.02); END LOOP;
    RETURN NULL;
END $$;

-- down
";

const OPEN: &str = "DELETE FROM gate";
const ASLEEP: &str = "wait_event = 'PgSleep'";
const WAITS: &str = "wait_event_type = 'Lock'";

const READER: &str = "BEGIN; SELECT FROM post";
const OLD: &str = "BEGIN ISOLATION LEVEL REPEATABLE READ; SELECT FROM post";

const FILLED: &str = "SELECT slug = 'post-1' FROM post";
const INDEXED: &str = "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('by_title')";
const NOT_INDEXED: &str = "to_regclass('by_title') IS NULL";
const LONG_UPDATE: &str = "CREATE TABLE tag (n int);\nUPDATE post SET slug = held('post-' || id);\n\n-- down\nDROP TABLE tag;\n";
const LONG_INDEX: &str = "-- outside a transaction\nCREATE INDEX CONCURRENTLY by_title ON post (held(title));\n\n-- down\nDROP INDEX CONCURRENTLY by_title;\n";
const INDEX: &str = "-- outside a transaction\nCREATE INDEX CONCURRENTLY by_title ON post (title);\n\n-- down\nDROP INDEX CONCURRENTLY by_title;\n";

/// The signal, and the code it exits with.
const TERM: (&str, i32) = ("TERM", 143);

/// Where a run is when the signal comes.
struct Place {
    command: &'static str,
    file: &'static str,
    /// What another session holds meanwhile.
    holder: Option<&'static str>,
    /// What the statement is seen waiting on.
    waits: &'static str,
    outcome: &'static str,
    /// `applied_at IS NULL`, where the migration is recorded.
    interrupted: Option<bool>,
    /// What holds once the work is whole.
    whole: &'static str,
}

/// Stop a run at `place`: its code is the signal's, nothing of it stays on the server, the
/// record says what the outcome says, and the next run finishes the work.
async fn stopped(place: Place, (signal, code): (&str, i32)) {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_base", BASE)]);
    let migrate = folder.on(lab.url()).json();
    migrate.run("up", 0);
    folder.write("2_change", place.file);
    if place.command == "down" {
        lab.execute(OPEN).await;
        migrate.run("up", 0);
        lab.execute("INSERT INTO gate VALUES (1)").await;
    }
    let mut holder = lab.session().await;
    if let Some(holds) = place.holder {
        holder.execute(sqlx::raw_sql(holds)).await.expect(holds);
    }

    let running = migrate.start(place.command);
    lab.until(1, place.waits).await;
    running.signal(signal);
    let printed = running.exits(code);
    assert_eq!(lab.sessions("state <> 'idle'").await, 0, "{printed}");
    let end = last_event(&printed);
    assert_eq!(end["message"], "migration run stopped", "{printed}");
    assert_eq!(end["signal"], format!("SIG{signal}"), "{printed}");
    assert_eq!(end["migration"], "2_change", "{printed}");
    assert_eq!(end["outcome"], place.outcome, "{printed}");
    let recorded: Vec<(bool,)> = lab
        .rows("SELECT applied_at IS NULL FROM nestrs_migrations WHERE name = '2_change'")
        .await;
    assert_eq!(recorded.first().map(|row| row.0), place.interrupted);

    holder.close().await.expect("it lets go");
    lab.execute(OPEN).await;
    migrate.run(place.command, 0);
    assert!(lab.is(place.whole).await, "{printed}");
}

#[tokio::test]
async fn up_waiting_for_a_table_is_stopped() {
    let place = Place {
        command: "up",
        file: "ALTER TABLE post ADD COLUMN more text;\n\n-- down\nALTER TABLE post DROP COLUMN more;\n",
        holder: Some(READER),
        waits: WAITS,
        outcome: "rolled back",
        interrupted: None,
        whole: "SELECT more IS NULL FROM post",
    };
    stopped(place, TERM).await;
}

const UPDATING: Place = Place {
    command: "up",
    file: LONG_UPDATE,
    holder: None,
    waits: ASLEEP,
    outcome: "rolled back",
    interrupted: None,
    whole: FILLED,
};

#[tokio::test]
async fn up_in_a_long_update_is_stopped_by_either_signal() {
    stopped(UPDATING, TERM).await;
    stopped(UPDATING, ("INT", 130)).await;
}

#[tokio::test]
async fn up_waiting_to_build_an_index_is_stopped() {
    let place = Place {
        command: "up",
        file: INDEX,
        holder: Some(OLD),
        waits: WAITS,
        outcome: "not rolled back: the next `migrate up` undoes it and starts it again",
        interrupted: Some(true),
        whole: INDEXED,
    };
    stopped(place, TERM).await;
}

#[tokio::test]
async fn up_building_an_index_is_stopped() {
    let place = Place {
        command: "up",
        file: LONG_INDEX,
        holder: None,
        waits: ASLEEP,
        outcome: "not rolled back: the next `migrate up` undoes it and starts it again",
        interrupted: Some(true),
        whole: INDEXED,
    };
    stopped(place, TERM).await;
}

#[tokio::test]
async fn up_in_a_block_that_commits_each_batch_is_stopped() {
    let place = Place {
        command: "up",
        file: "-- outside a transaction\nDO $$ BEGIN\n    LOOP\n        UPDATE post SET slug = 'post-' || id WHERE slug IS NULL;\n        EXIT WHEN NOT FOUND;\n        COMMIT;\n        PERFORM held('next');\n    END LOOP;\nEND $$;\n\n-- down\n",
        holder: None,
        waits: ASLEEP,
        outcome: "not rolled back: the next `migrate up` runs it again as it is",
        interrupted: Some(true),
        whole: FILLED,
    };
    stopped(place, TERM).await;
}

#[tokio::test]
async fn down_waiting_for_a_table_is_stopped() {
    let place = Place {
        command: "down",
        file: "CREATE TABLE tag (n int);\n\n-- down\nDROP TABLE tag;\nALTER TABLE post DROP COLUMN slug;\n",
        holder: Some(READER),
        waits: WAITS,
        outcome: "rolled back",
        interrupted: Some(false),
        whole: "to_regclass('tag') IS NULL",
    };
    stopped(place, TERM).await;
}

#[tokio::test]
async fn down_in_a_long_update_is_stopped() {
    let place = Place {
        command: "down",
        file: "CREATE TABLE tag (n int);\n\n-- down\nDROP TABLE tag;\nUPDATE post SET title = held('undone');\n",
        holder: None,
        waits: ASLEEP,
        outcome: "rolled back",
        interrupted: Some(false),
        whole: "SELECT title = 'undone' FROM post",
    };
    stopped(place, TERM).await;
}

#[tokio::test]
async fn down_waiting_to_drop_an_index_is_stopped() {
    let place = Place {
        command: "down",
        file: INDEX,
        holder: Some(OLD),
        waits: WAITS,
        outcome: "undone in part: the next `migrate up` or `migrate down` goes on from there",
        interrupted: Some(true),
        whole: NOT_INDEXED,
    };
    stopped(place, TERM).await;
}

/// A lab whose list is [`BASE`] and `file`, the gate shut.
async fn gated(file: &str) -> (Lab, Folder) {
    (
        Lab::new().await,
        Folder::new(&[("1_base", BASE), ("2_change", file)]),
    )
}

#[tokio::test]
async fn a_run_killed_leaves_the_server_and_the_next_one_finishes() {
    for (file, whole) in [(LONG_UPDATE, FILLED), (LONG_INDEX, INDEXED)] {
        let (mut lab, folder) = gated(file).await;
        let migrate = folder.on(lab.url());
        let running = migrate.start("up");
        lab.until(1, ASLEEP).await;
        running.signal("KILL");
        assert_eq!(running.end().0, None, "by the signal");
        lab.until(0, "true").await;
        lab.execute(OPEN).await;
        migrate.run("up", 0);
        assert!(lab.is(whole).await, "{file}");
    }
}

const SWALLOWS_ONE: &str = "DO $$ BEGIN\n    BEGIN PERFORM held('first'); EXCEPTION WHEN query_canceled THEN NULL; END;\n    PERFORM held('second');\nEND $$;\n\n-- down\n";
const SWALLOWS_ALL: &str = "DO $$ BEGIN\n    WHILE EXISTS (SELECT FROM gate) LOOP\n        BEGIN PERFORM held('again'); EXCEPTION WHEN query_canceled THEN NULL; END;\n    END LOOP;\nEND $$;\n\n-- down\n";

#[tokio::test]
async fn a_block_that_swallows_a_cancel_is_sent_another_then_cut() {
    for (file, stop, outcome) in [
        // Past any stall: only another cancel ends this one.
        (SWALLOWS_ONE, WITHIN, "rolled back"),
        (
            SWALLOWS_ALL,
            Duration::from_millis(1500),
            "rolled back; the server was not heard, and stops within a second",
        ),
    ] {
        let (mut lab, folder) = gated(file).await;
        let migrate = folder.on(lab.url()).json().waits(Waits {
            stop,
            ..Waits::default()
        });
        let running = migrate.start("up");
        lab.until(1, ASLEEP).await;
        running.signal("TERM");
        assert_eq!(last_event(&running.exits(143))["outcome"], outcome);
        lab.until(0, "true").await;
        assert_eq!(lab.applied().await, ["1_base"]);
    }
}

#[tokio::test]
async fn a_second_signal_exits_at_once() {
    let (mut lab, folder) = gated(SWALLOWS_ALL).await;
    let migrate = folder.on(lab.url()).waits(Waits {
        stop: Duration::from_secs(60),
        ..Waits::default()
    });
    let running = migrate.start("up");
    lab.until(1, ASLEEP).await;
    let asked = Instant::now();
    running.signal("TERM");
    // Two of one signal at once are one.
    tokio::time::sleep(Duration::from_millis(300)).await;
    running.signal("TERM");
    let printed = running.exits(143);
    assert!(asked.elapsed() < Duration::from_secs(30));
    assert!(printed.contains("step=\"migrate\""), "{printed}");
}

/// Its `COMMIT` waits on the gate.
const LATE: &str = "CREATE TABLE late (n int);\nCREATE CONSTRAINT TRIGGER late AFTER INSERT ON late DEFERRABLE INITIALLY DEFERRED\nFOR EACH ROW EXECUTE FUNCTION wait();\nINSERT INTO late VALUES (1);\n\n-- down\n";

#[tokio::test]
async fn a_commit_is_never_cancelled_and_nothing_begins_after_it() {
    for (more, code) in [
        (None, 0),
        (Some("CREATE TABLE more (n int);\n\n-- down\n"), 143),
    ] {
        let (mut lab, folder) = gated(LATE).await;
        if let Some(more) = more {
            folder.write("3_more", more);
        }
        let running = folder.on(lab.url()).json().start("up");
        lab.until(1, "wait_event = 'PgSleep' AND query = 'COMMIT'")
            .await;
        running.signal("TERM");
        tokio::time::sleep(Duration::from_millis(300)).await;
        lab.execute(OPEN).await;
        let printed = running.exits(code);
        assert_eq!(lab.applied().await, ["1_base", "2_change"], "{printed}");
        if more.is_some() {
            let end = last_event(&printed);
            assert_eq!(end["outcome"], "between two migrations", "{printed}");
            assert_eq!((&end["done"], &end["left"]), (&2.into(), &1.into()));
        }
    }
}

#[tokio::test]
async fn a_signal_while_another_run_holds_the_lock_ends_with_nothing_run() {
    let mut lab = Lab::new().await;
    lab.hold_the_lock().await;
    let folder = Folder::new(&[]);
    let running = folder.on(lab.url()).json().start("up");
    lab.until(1, "query LIKE '%lock%'").await;
    running.signal("TERM");
    let end = last_event(&running.exits(143));
    assert_eq!(end["outcome"], "nothing was run");
}

/// A regression's bound, never a pace.
const WITHIN: Duration = Duration::from_secs(30);

/// `up` through `relay`, in a statement the gate holds, a silent server given `answer`.
async fn held_through(relay: &Relay, lab: &mut Lab, folder: &Folder, answer: Duration) -> Running {
    let waits = Waits {
        answer,
        ..Waits::default()
    };
    let running = folder.on(relay.url()).json().waits(waits).start("up");
    lab.until(1, ASLEEP).await;
    running
}

/// Wait until the run asked twice more: what the first was answered ended nothing.
async fn asked_twice(relay: &Relay) {
    let asked = relay.accepted();
    wait_until(WITHIN, || relay.accepted() >= asked + 2).await;
}

/// What `running` printed, once it exited with `code`, its relay served meanwhile.
async fn ended(mut running: Running, code: i32) -> String {
    wait_until(WITHIN, || {
        running.0.try_wait().expect("its status").is_some()
    })
    .await;
    running.exits(code)
}

#[tokio::test]
async fn a_server_gone_silent_is_waited_for_until_it_no_longer_holds_the_session() {
    let (mut lab, folder) = gated(LONG_UPDATE).await;
    let relay = Relay::start(lab.url()).await;
    let running = held_through(&relay, &mut lab, &folder, Duration::from_secs(5)).await;
    relay.silence();
    asked_twice(&relay).await;
    lab.execute(TERMINATE).await;
    let end = last_event(&ended(running, 1).await);
    assert_eq!(
        end["error"],
        "the database gave no answer: the server no longer holds the session"
    );
    assert_eq!(end["outcome"], "rolled back");
}

#[tokio::test]
async fn a_server_gone_silent_in_a_commit_ends_the_run_and_what_became_of_it_is_not_known() {
    let (mut lab, folder) = gated(LATE).await;
    let relay = Relay::start(lab.url()).await;
    let running = held_through(&relay, &mut lab, &folder, Duration::from_secs(5)).await;
    assert_eq!(lab.sessions("query = 'COMMIT'").await, 1);
    relay.silence();
    lab.execute(TERMINATE).await;
    let end = last_event(&ended(running, 1).await);
    assert_eq!(
        end["error"],
        "the database gave no answer: the server no longer holds the session"
    );
    assert_eq!(
        end["outcome"],
        "its commit was not answered: `migrate status` says whether it holds"
    );
}

#[tokio::test]
async fn a_server_no_connection_reaches_any_more_ends_the_run_once_it_was_waited_for() {
    let (mut lab, folder) = gated(LONG_UPDATE).await;
    let relay = Relay::start(lab.url()).await;
    let running = held_through(&relay, &mut lab, &folder, Duration::from_secs(1)).await;
    relay.silence();
    relay.close();
    let end = last_event(&ended(running, 1).await);
    let error = end["error"].as_str().expect("an error");
    assert!(
        error.starts_with(
            "the database gave no answer: a second connection got none in 1s either: "
        ),
        "{error}"
    );
    assert_eq!(end["outcome"], "rolled back");
}

#[tokio::test]
async fn a_role_with_no_connection_left_goes_on_and_has_its_own_cut_when_stopped() {
    let (mut lab, folder) = gated(LONG_UPDATE).await;
    let role = Role::new(&mut lab, "CONNECTION LIMIT 1").await;
    lab.execute(&format!("GRANT ALL ON SCHEMA public TO \"{}\"", role.name))
        .await;
    let relay = Relay::start(&role.url()).await;
    let running = held_through(&relay, &mut lab, &folder, Duration::from_secs(5)).await;
    asked_twice(&relay).await;
    running.signal("TERM");
    let printed = ended(running, 143).await;
    assert!(printed.contains("taken as held"), "{printed}");
    let end = last_event(&printed);
    assert_eq!(
        end["outcome"],
        "rolled back; the server was not heard, and stops within a second"
    );
    lab.until(0, "true").await;
    assert_eq!(lab.applied().await, ["1_base"]);
}

const TERMINATE: &str = "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
     WHERE datname = current_database() AND application_name = 'nestrs migrate'";

#[tokio::test]
async fn a_session_the_server_ends_is_a_failure() {
    let (mut lab, folder) = gated(LONG_UPDATE).await;
    let running = folder.on(lab.url()).json().start("up");
    lab.until(1, ASLEEP).await;
    lab.execute(TERMINATE).await;
    let end = last_event(&running.exits(1));
    assert_eq!(end["message"], "migration failed");
    assert_eq!(end["outcome"], "rolled back");
}

#[tokio::test]
async fn whenever_it_is_stopped_a_table_stands_exactly_when_it_is_recorded() {
    let names = ["a", "b", "c", "d", "e", "f"];
    let folder = Folder::new(&[]);
    for name in names {
        folder.write(
            &format!("{name}_1"),
            &format!("CREATE TABLE {name} (n int);\nSELECT pg_sleep(0.03);\n\n-- down\nDROP TABLE {name};\nSELECT pg_sleep(0.03);\n"),
        );
        folder.write(
            &format!("{name}_2"),
            &format!("-- outside a transaction\nCREATE INDEX CONCURRENTLY {name}_n ON {name} (n);\n\n-- down\nDROP INDEX CONCURRENTLY {name}_n;\n"),
        );
    }
    let (mut lab, mut never) = (Lab::new().await, Lab::new().await);
    let migrate = folder.on(lab.url());
    for round in 0_u64..16 {
        let command = if round % 4 == 3 { "down 3" } else { "up" };
        let mut running = migrate.start(command);
        tokio::time::sleep(Duration::from_millis(round * 7919 % 300)).await;
        // It may end first.
        running.signalled("TERM");
        running.0.wait().expect("it ends");
        let created = lab.is("to_regclass('nestrs_migrations') IS NOT NULL").await;
        let applied = if created {
            lab.applied().await
        } else {
            Vec::new()
        };
        for name in names {
            let stands = lab.is(&format!("to_regclass('{name}') IS NOT NULL")).await;
            let recorded = applied.contains(&format!("{name}_1"));
            assert_eq!(stands, recorded, "{name} after {round}");
        }
    }
    migrate.run("up", 0);
    folder.on(never.url()).run("up", 0);
    assert_eq!(lab.schema().await, never.schema().await);
}
