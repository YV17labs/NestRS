//! Covers `src/migrations/ended.rs`: the end of a run that failed is its last line.

use crate::child::Folder;
use crate::lab::{Lab, last_event};

#[tokio::test]
async fn a_failure_is_the_last_line_as_one_event_and_as_a_block() {
    let mut lab = Lab::new().await;
    let folder = Folder::new(&[
        ("1_a", "CREATE TABLE a (n int);\n\n-- down\nDROP TABLE a;\n"),
        ("2_a", "CREATE TABLE a (n int);\n\n-- down\nDROP TABLE a;\n"),
        ("3_b", "CREATE TABLE b (n int);\n\n-- down\nDROP TABLE b;\n"),
    ]);
    let migrate = folder.on(lab.url());
    let printed = migrate.run("up", 1);
    let block = &printed[printed.find("ERROR").expect(&printed)..];
    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(lines[0], "ERROR migration failed", "{printed}");
    for line in [
        "      migration  2_a",
        "      outcome    rolled back",
        "      done       1",
        "      left       2",
    ] {
        assert!(lines.contains(&line), "{line}: {printed}");
    }

    let printed = migrate.json().run("up", 1);
    let event = last_event(&printed);
    assert_eq!(event["message"], "migration failed", "{printed}");
    assert_eq!(event["migration"], "2_a", "{printed}");
    assert_eq!((&event["done"], &event["left"]), (&0.into(), &2.into()));
    assert_eq!(printed.matches("\"ERROR\"").count(), 1, "{printed}");
    assert_eq!(lab.applied().await, ["1_a"]);
}
