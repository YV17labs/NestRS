//! `nestrs g migration <name> --remove`: the migration of that name and each one listed after it leave
//! where the app's own `migrate`, here a `cargo` of the test's, says that none is held.

use std::fs;

use super::draft::{Workspace, list};
use crate::harness::{ENV_PREFIX_VAR, files_under};

const NAMES: [&str; 3] = [
    "20260101_000000_init",
    "20260102_000000_add_slug",
    "20260102_000001_index_slug",
];

/// One listing [`NAMES`], each with its file, whose `migrate` prints `status` and exits `code`.
fn listing(status: &str, code: i32) -> Workspace {
    let [init, add, index] = NAMES;
    let names = format!("\n    \"{init}\", // the first\n    \"{add}\",\n    \"{index}\",\n");
    let workspace = Workspace::new(&names, &[], code).answering(status);
    for name in NAMES {
        fs::write(workspace.file(name), "SELECT 1;\n").unwrap();
    }
    workspace
}

fn status(states: [&str; 3]) -> String {
    let lines = NAMES.iter().zip(states);
    let lines =
        lines.map(|(name, state)| format!("  {state:<11} {name:<26}  2026-01-02, development\n"));
    format!("app, as me\n{}1 pending\n", lines.collect::<String>())
}

#[test]
fn the_one_named_and_each_after_it_leave_with_their_files() {
    let workspace = listing(&status(["applied", "pending", "pending"]), 0);
    let before = files_under(&workspace.root());
    let gone = "  - crates/migrations/sql/20260102_000000_add_slug.sql\n  \
                - crates/migrations/sql/20260102_000001_index_slug.sql\n  \
                ~ crates/migrations/src/lib.rs\n";
    let said = workspace.ok(&["add_slug", "--remove", "--dry-run"]);
    let shown = format!("Would remove 2 files\nDry run — no files written.\n\n{gone}");
    assert_eq!(said, shown);
    assert_eq!(files_under(&workspace.root()), before);

    let said = workspace.ok(&["add_slug", "--remove"]);
    assert_eq!(said, format!("Removed 2 files\n{gone}"));
    let given = workspace.given();
    assert_eq!(given[1], "development");
    assert_eq!(
        given[2..].join(" "),
        "run -p migrations --bin migrate -- status"
    );
    let left = format!("\n    \"{}\", // the first\n", NAMES[0]);
    assert_eq!(workspace.lib(), list(&left));
    let files = NAMES.map(|name| workspace.file(name).exists());
    assert_eq!(files, [true, false, false]);
}

#[test]
fn the_database_asked_is_the_one_the_recipes_apply_them_to() {
    let workspace = listing(&status(["applied"; 3]), 0);
    let output = workspace.run(&["add_slug", "--remove"], &[("NESTRS_ENV", "test")]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(workspace.given()[1], "development");
}

#[test]
fn none_leaves_where_the_database_holds_one_or_does_not_say() {
    for (states, held) in [
        (["applied", "applied", "pending"], 1),
        (["applied", "pending", "interrupted"], 1),
        (["applied", "changed", "applied"], 2),
        // What is not said to be pending may be held.
        (["applied", "pending", "other"], 1),
    ] {
        let refused = listing(&status(states), 0).refused(&["add_slug", "--remove"]);
        let them = if held == 1 { "it" } else { "them" };
        let why = format!(
            "nothing was removed: the database of `development` holds {held} of these. Undo {them} \
             first: nestrs run db down {held}\n"
        );
        assert!(refused.ends_with(&why), "{states:?}: {refused}");
    }

    let silent = listing(
        "ERROR nothing was run\n      why        it does not answer\n",
        1,
    );
    let before = files_under(&silent.root());
    let output = silent.run(&["add_slug", "--remove"], &[]);
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        said,
        "ERROR nothing was run\n      why        it does not answer\n"
    );
    assert_eq!(output.stderr, b"");
    assert_eq!(files_under(&silent.root()), before);
}

#[test]
fn what_is_not_there_to_take_back_is_refused_before_the_app_runs() {
    let workspace = listing(&status(["pending"; 3]), 0);
    let refused = workspace.refused(&["add_title", "--remove"]);
    let why = "no migration listed is named `add_title`";
    assert!(refused.contains(why), "{refused}");
    for other in [
        &["--empty"][..],
        &["--squash"],
        &["--drop", "post.title"],
        &["--check"],
    ] {
        let refused = workspace.refused(&[&["add_slug", "--remove"], other].concat());
        assert!(refused.contains("cannot be used with"), "{refused}");
    }
    let env = [(ENV_PREFIX_VAR, "ACME"), ("ACME_ENV", "production")];
    let output = workspace.run(&["add_slug", "--remove"], &env);
    let refused = String::from_utf8_lossy(&output.stderr);
    let why = "`ACME_ENV` is `production` here";
    assert!(
        !output.status.success() && refused.contains(why),
        "{refused}"
    );
    // The `cargo` of the test writes down what it is given.
    assert!(
        !workspace.root().parent().unwrap().join("given").exists(),
        "the app ran"
    );
}

#[test]
fn of_two_of_one_name_the_last_leaves() {
    let names = "\"20260101_000000_fill\", \"20260102_000000_fill\"";
    let status = "app, as me\n  applied     20260101_000000_fill  2026-01-02, development\n  \
                  pending     20260102_000000_fill\n1 pending\n";
    let workspace = Workspace::new(names, &[], 0).answering(status);
    for name in ["20260101_000000_fill", "20260102_000000_fill"] {
        fs::write(workspace.file(name), "SELECT 1;\n").unwrap();
    }
    workspace.ok(&["fill", "--remove"]);
    assert_eq!(workspace.lib(), list("\"20260101_000000_fill\","));
}
