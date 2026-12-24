//! Covers `src/migrations/plan.rs`: what `up` and `down` make of what the database
//! records.

use crate::child::Folder;
use crate::lab::Lab;

const A: &str = "CREATE TABLE a (n int);\n\n-- down\nDROP TABLE a;\n";
const B: &str = "CREATE TABLE b (n int);\n\n-- down\nDROP TABLE b;\n";
const C: &str = "CREATE TABLE c (n int);\n\n-- down\nDROP TABLE c;\n";

#[tokio::test]
async fn up_applies_what_is_pending_and_down_undoes_the_last_first() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_a", A), ("2_b", B), ("3_c", C)]);
    let migrate = folder.on(lab.url());
    let empty = lab.schema().await;

    migrate.run("up --to 2_b", 0);
    assert_eq!(lab.applied().await, ["1_a", "2_b"]);
    let printed = migrate.run("up --to s3cr3t", 1);
    assert!(printed.contains("no migration of that name"), "{printed}");
    assert!(!printed.contains("s3cr3t"), "{printed}");
    migrate.run("up", 0);
    assert_eq!(lab.applied().await, ["1_a", "2_b", "3_c"]);
    let printed = migrate.run("up", 0);
    assert!(
        printed.contains("migration run done applied=0"),
        "{printed}"
    );

    let printed = migrate.run("down 99", 1);
    assert!(
        printed.contains("down 99 asked, and 3 are applied"),
        "{printed}"
    );
    assert_eq!(lab.applied().await.len(), 3, "nothing was undone");
    let printed = migrate.run("down 2", 0);
    let undone = |name| {
        printed
            .find(&format!("migration={name:?}"))
            .expect(&printed)
    };
    assert!(undone("3_c") < undone("2_b"), "{printed}");
    assert_eq!(lab.applied().await, ["1_a"]);
    migrate.run("down", 0);
    assert_eq!(lab.schema().await, empty);
}

#[tokio::test]
async fn a_file_changed_since_it_was_applied_is_refused_but_for_its_down_and_its_line_ends() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_a", A)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    folder.write(
        "1_a",
        &A.replace("DROP TABLE a", "DROP TABLE IF EXISTS a")
            .replace('\n', "\r\n"),
    );
    migrate.run("up", 0);

    folder.write("1_a", &A.replace("int", "bigint"));
    folder.write("2_b", B);
    for command in ["up", "down"] {
        let printed = migrate.run(command, 1);
        assert!(
            printed.contains("1_a changed since it was applied on "),
            "{printed}"
        );
    }
    assert_eq!(lab.applied().await, ["1_a"]);
}

#[tokio::test]
async fn what_another_release_applied_is_said_and_left_and_an_older_file_is_applied() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_a", A), ("3_c", C)]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);

    folder.remove("3_c");
    folder.write("2_b", B);
    let printed = migrate.run("up", 0);
    for said in [
        "migrations of another release are applied names=\"3_c\"",
        "older than one already applied names=\"2_b\"",
    ] {
        assert!(printed.contains(said), "{printed}");
    }
    assert_eq!(lab.applied().await, ["1_a", "3_c", "2_b"]);
    migrate.run("down", 0);
    let printed = migrate.run("down", 1);
    assert!(
        printed.contains("3_c was applied by another release"),
        "{printed}"
    );
    assert_eq!(lab.applied().await, ["1_a", "3_c"]);
}

#[tokio::test]
async fn one_that_cannot_be_undone_stops_the_whole_plan_and_one_with_nothing_to_undo_none() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[
        ("1_a", A),
        ("2_fill", "INSERT INTO a VALUES (1);\n\n-- down\n"),
        (
            "3_drop",
            "ALTER TABLE a DROP COLUMN n;\n\n-- cannot be undone: the numbers are gone\n-- with the column\n",
        ),
        ("4_c", C),
    ]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    let printed = migrate.run("down 2", 1);
    assert!(
        printed.contains("3_drop cannot be undone: the numbers are gone with the column"),
        "{printed}"
    );
    assert_eq!(lab.applied().await.len(), 4, "nothing was undone");

    lab.execute("DELETE FROM nestrs_migrations WHERE name > '3'")
        .await;
    migrate.run("down", 0);
    assert_eq!(lab.applied().await, ["1_a"]);
    assert!(lab.is("EXISTS (SELECT FROM a)").await, "its row stays");
}

#[tokio::test]
async fn an_interrupted_one_whose_file_moved_inside_a_transaction_is_refused_until_it_moves_back() {
    const OUTSIDE: &str = "-- outside a transaction\n";
    const INDEX: &str =
        "CREATE INDEX CONCURRENTLY a_n ON a (n);\n\n-- down\nDROP INDEX CONCURRENTLY a_n;\n";
    const RECORD: &str = "SELECT concat_ws(' ', nestrs_migrations.*) FROM nestrs_migrations";
    const WHY: &str = "2_index was interrupted outside a transaction and its file now runs inside one: put `-- outside a transaction` back as its first line and run it again, or remove by hand what it left, then DELETE FROM nestrs_migrations WHERE name = '2_index'";
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[("1_a", A), ("2_index", &format!("{OUTSIDE}{INDEX}"))]);
    let migrate = folder.on(lab.url());
    migrate.run("up", 0);
    lab.execute("UPDATE nestrs_migrations SET applied_at = NULL WHERE name LIKE '2%'")
        .await;
    folder.write("2_index", &INDEX.replace(" CONCURRENTLY", ""));
    folder.write("3_c", C);

    let (schema, record) = (lab.schema().await, lab.rows::<(String,)>(RECORD).await);
    for command in [
        "up",
        "down",
        "reset",
        "refresh",
        "up --dry-run",
        "down --dry-run",
    ] {
        let printed = migrate.run(command, 1);
        assert!(printed.contains(WHY), "{command}: {printed}");
        assert_eq!(lab.schema().await, schema, "{command}");
        assert_eq!(lab.rows::<(String,)>(RECORD).await, record, "{command}");
    }

    folder.write("2_index", &format!("{OUTSIDE}{INDEX}"));
    migrate.run("up", 0);
    assert_eq!(lab.applied().await, ["1_a", "2_index", "3_c"]);
    assert!(
        lab.is("SELECT bool_and(applied_at IS NOT NULL) FROM nestrs_migrations")
            .await
    );
}
