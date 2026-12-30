//! Covers `src/migrations/apply.rs`: a migration and its record, both or neither, and
//! nothing of its session left to the next.

use std::time::Duration;

use nest_rs_orm::__private::Waits;
use sqlx::Executor as _;

use crate::child::Folder;
use crate::lab::{Lab, events, last_event};

const POST: &str = "CREATE TABLE post (id int, title text);\n\n-- down\nDROP TABLE post;\n";
const INDEX: &str = "-- outside a transaction\nCREATE INDEX CONCURRENTLY post_title ON post (title);\n\n-- down\nDROP INDEX CONCURRENTLY post_title;\n";

/// Whether the index of [`INDEX`] serves.
const VALID: &str = "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass('post_title')";
const GONE: &str = "to_regclass('post_title') IS NULL";

/// What a run killed during its last migration leaves.
const INTERRUPT: &str = "UPDATE nestrs_migrations SET applied_at = NULL WHERE place = (SELECT max(place) FROM nestrs_migrations)";
const INTERRUPTED: &str =
    "SELECT applied_at IS NULL FROM nestrs_migrations ORDER BY place DESC LIMIT 1";

/// What a run says of a statement it passes over.
const PASSED_OVER: &str = "a statement names what is not there: passed over";

#[tokio::test]
async fn what_a_file_leaves_in_the_session_reaches_neither_the_next_nor_the_record() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[
        (
            "1_a",
            "CREATE TABLE a (n int);\nSELECT pg_catalog.set_config('search_path', '', false);\n\
             SET statement_timeout = '1h';\nSET SESSION AUTHORIZATION pg_read_all_data;\n\n\
             -- down\nDROP TABLE a;\nSET ROLE pg_read_all_data;\n",
        ),
        (
            "2_b",
            "CREATE TABLE b (n int);\nDO $$ BEGIN\n\
             IF current_setting('statement_timeout') = '1h' THEN RAISE 'still bounded'; END IF;\n\
             END $$;\n\n-- down\nDROP TABLE b;\n\
             SELECT pg_catalog.set_config('search_path', '', false);\nSET ROLE pg_read_all_data;\n",
        ),
    ]);
    let migrate = folder.on(lab.url());
    let empty = lab.schema().await;
    migrate.run("up", 0);
    assert!(
        lab.is("SELECT count(*) = 2 FROM pg_tables WHERE tablename IN ('a', 'b') AND schemaname = 'public' AND tableowner = current_user")
            .await
    );
    assert_eq!(lab.applied().await, ["1_a", "2_b"]);
    migrate.run("down 2", 0);
    assert_eq!(lab.schema().await, empty);
}

#[tokio::test]
async fn what_a_file_opens_in_the_session_is_closed_before_the_next() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[
        ("1_post", POST),
        (
            "2_a",
            "CREATE TEMP TABLE post AS SELECT 1 AS id;\nPREPARE moved AS SELECT 1;\n\
             DECLARE moved CURSOR WITH HOLD FOR SELECT 1;\nCREATE SEQUENCE s;\n\
             SELECT nextval('s');\nLISTEN news;\n\n-- down\n",
        ),
        (
            "3_b",
            "ALTER TABLE post ADD COLUMN slug text;\nPREPARE moved AS SELECT 2;\n\
             DECLARE moved CURSOR WITH HOLD FOR SELECT 2;\n\
             DO $$ BEGIN\n\
             IF EXISTS (SELECT pg_listening_channels()) THEN RAISE 'still listening'; END IF;\n\
             PERFORM currval('s'); RAISE 'still there';\n\
             EXCEPTION WHEN object_not_in_prerequisite_state THEN NULL; END $$;\n\n-- down\n",
        ),
    ]);
    folder.on(lab.url()).run("up", 0);
    assert!(
        lab.is("EXISTS (SELECT FROM information_schema.columns WHERE table_schema = 'public' AND table_name = 'post' AND column_name = 'slug')")
            .await
    );
}

#[tokio::test]
async fn a_migration_whose_record_is_refused_leaves_nothing() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[(
        "1_a",
        "CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RAISE 'no'; END$$;\n\
         CREATE TRIGGER refuse BEFORE INSERT OR DELETE ON nestrs_migrations\n\
         FOR EACH ROW WHEN (pg_trigger_depth() = 0) EXECUTE FUNCTION refuse();\n\n-- down\n\
         DROP FUNCTION refuse CASCADE;\nCREATE TABLE a (n int);\n",
    )]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    let before = lab.schema().await;

    folder.write("2_b", "CREATE TABLE b (n int);\n\n-- down\nDROP TABLE b;\n");
    for command in ["up", "down"] {
        let printed = migrate.run(command, 1);
        assert!(printed.contains("rolled back"), "{printed}");
        assert_eq!(lab.applied().await, ["1_a"], "{command}");
        assert_eq!(lab.schema().await, before, "{command}");
    }
}

#[tokio::test]
async fn a_table_in_use_is_tried_five_times_then_left_as_it_was() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_a", "CREATE TABLE a (n int);\n\n-- down\nDROP TABLE a;\n")]);
    let migrate = folder.on(lab.url()).waits(Waits {
        table: Duration::from_millis(50),
        ..Waits::default()
    });
    migrate.run("up", 0);
    folder.write(
        "2_m",
        "PREPARE twice AS SELECT 1;\nCREATE TABLE b (n int);\nALTER TABLE a ADD COLUMN m int;\n\n-- down\n",
    );
    let mut reader = lab.session().await;
    let read = reader.execute(sqlx::raw_sql("BEGIN; SELECT FROM a")).await;
    read.expect("it reads");

    let printed = migrate.run("up", 1);
    assert_eq!(
        printed.matches("a table is in use: trying again").count(),
        4,
        "{printed}"
    );
    assert!(printed.contains("      code       55P03"), "{printed}");
    assert!(lab.is("to_regclass('b') IS NULL").await);
    assert_eq!(lab.applied().await, ["1_a"]);
}

#[tokio::test]
async fn one_outside_a_transaction_is_applied_and_undone() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST), ("3_index", INDEX)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    assert!(lab.is(VALID).await && !lab.is(INTERRUPTED).await);
    migrate.run("down", 0);
    assert!(lab.is(GONE).await);
    assert_eq!(lab.applied().await, ["1_post"]);
}

#[tokio::test]
async fn an_interrupted_one_is_finished_either_way_whether_its_object_is_there_or_not() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST), ("3_index", INDEX)]);
    let migrate = folder.on(lab.url());
    for left in ["SELECT 1", "DROP INDEX post_title"] {
        migrate.run("up", 0);
        lab.execute(&format!("{INTERRUPT}; {left}")).await;
        migrate.run("down", 0);
        assert!(lab.is(GONE).await, "{left}");
        assert_eq!(lab.applied().await, ["1_post"], "{left}");
    }
    for left in ["SELECT 1", "DROP INDEX post_title"] {
        migrate.run("up", 0);
        folder.write(
            "2_tag",
            "CREATE TABLE tag (n int);\n\n-- down\nDROP TABLE tag;\n",
        );
        lab.execute(&format!("{INTERRUPT}; {left}")).await;
        let printed = migrate.run("up", 0);
        assert!(
            printed.contains("interrupted before: undone, then applied again"),
            "{printed}"
        );
        assert!(lab.is(VALID).await && !lab.is(INTERRUPTED).await, "{left}");
        // The last applied is the first undone.
        assert_eq!(
            lab.applied().await,
            ["1_post", "2_tag", "3_index"],
            "{left}"
        );
        migrate.run("down", 0);
        assert!(
            lab.is(GONE).await && lab.is("to_regclass('tag') IS NOT NULL").await,
            "{left}"
        );
        migrate.run("down", 0);
        assert!(lab.is("to_regclass('tag') IS NULL").await, "{left}");
        folder.remove("2_tag");
    }
}

#[tokio::test]
async fn an_interrupted_one_nothing_undoes_carries_what_settles_it() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[
        ("1_post", POST),
        (
            "2_index",
            "-- outside a transaction\nCREATE INDEX CONCURRENTLY post_title ON post (title);\n\n\
             -- cannot be undone: every page reads by it\n",
        ),
    ]);
    let migrate = folder.on(lab.url()).json();
    migrate.run("up", 0);
    lab.execute(INTERRUPT).await;
    let end = last_event(&migrate.run("up", 1));
    assert_eq!(
        end["outcome"],
        "not rolled back: the next `migrate up` runs it again as it is"
    );
    let remedy = end["remedy"].as_str().expect("a remedy");
    let update = &remedy[remedy.find("UPDATE").expect(remedy)..];
    lab.execute(update).await;
    migrate.run("up", 0);
    assert!(!lab.is(INTERRUPTED).await);
}

#[tokio::test]
async fn what_an_interrupted_one_never_made_is_undone_whatever_its_kind() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST)]);
    let migrate = folder.on(lab.url()).json();
    for undo in [
        "DROP TABLE never_made",
        "ALTER TABLE post DROP COLUMN never_made",
        "DROP INDEX never_made",
        "DROP FUNCTION never_made()",
        "DROP SCHEMA never_made",
        "DROP DATABASE never_made",
    ] {
        folder.write(
            "2_made",
            &format!("-- outside a transaction\nSELECT 1;\n\n-- down\n{undo};\n"),
        );
        migrate.run("up", 0);
        lab.execute(INTERRUPT).await;
        let said = events(&migrate.run("down", 0), PASSED_OVER);
        assert_eq!(said.len(), 1, "{undo}");
        assert_eq!(lab.applied().await, ["1_post"], "{undo}");
    }
}

#[tokio::test]
async fn a_down_outside_a_transaction_that_fails_is_gone_on_from() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_post", POST), ("2_index", INDEX)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    lab.execute("DROP INDEX post_title").await;
    let printed = migrate.run("down", 1);
    assert!(
        printed
            .contains("undone in part: the next `migrate up` or `migrate down` goes on from there"),
        "{printed}"
    );
    assert!(lab.is(INTERRUPTED).await);
    migrate.run("down", 0);
    assert_eq!(lab.applied().await, ["1_post"]);
}

#[tokio::test]
async fn an_index_the_rows_break_is_undone_at_once_and_built_once_they_are_corrected() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[
        ("1_post", POST),
        (
            "2_rows",
            "INSERT INTO post VALUES (1, 'same'), (2, 'same');\n\n-- down\n",
        ),
        ("3_index", &INDEX.replace("CREATE", "CREATE UNIQUE")),
    ]);
    let migrate = folder.on(lab.url());
    let printed = migrate.run("up", 1);
    assert!(
        printed.contains("outcome    undone: the next `migrate up` starts it again"),
        "{printed}"
    );
    assert!(lab.is(GONE).await, "an invalid one still refuses rows");
    lab.execute("DELETE FROM post WHERE id = 2").await;
    migrate.run("up", 0);
    assert!(lab.is(VALID).await && !lab.is(INTERRUPTED).await);
}
